//! Macros: typed text and commands by id, in the format of the shared `macros` store
//! (`{ "t": "type", "text": … }` and `{ "t": "cmd", "id": … }`).
use crate::editor::Motion;
use crate::state::EditCmd;
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Type(String),
    Command(String, Value),
}

impl Step {
    pub fn parse(v: &Value) -> Option<Self> {
        match v["t"].as_str()? {
            "type" => Some(Self::Type(v["text"].as_str()?.to_string())),
            "cmd" => Some(Self::Command(v["id"].as_str()?.to_string(), v["args"].clone())),
            _ => None,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Self::Type(t) => json!({ "t": "type", "text": t }),
            Self::Command(id, Value::Null) => json!({ "t": "cmd", "id": id }),
            Self::Command(id, args) => json!({ "t": "cmd", "id": id, "args": args }),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Type(t) => format!("Type \"{}\"", t.replace('\n', "⏎")),
            Self::Command(id, Value::Null) => format!("Command {id}"),
            Self::Command(id, args) => format!("Command {id} {args}"),
        }
    }
}

/// Playing or recording from inside a macro makes no sense.
const NOT_RECORDED: [&str; 9] = [
    "macro.startRecording", "macro.stopRecording", "macro.toggleRecording", "macro.play", "macro.playMultiple", "macro.playToEnd", "macro.playOnSelection", "workbench.commandPalette", "workbench.quickOpen",
];

#[derive(Default)]
pub struct Recorder {
    pub on: bool,
    steps: Vec<Step>,
}

impl Recorder {
    pub fn start(&mut self) {
        self.on = true;
        self.steps.clear();
    }

    pub fn stop(&mut self) -> Vec<Step> {
        self.on = false;
        std::mem::take(&mut self.steps)
    }

    /// Text typed in one go becomes one step, up to a line break.
    pub fn typed(&mut self, text: &str) {
        if !self.on || text.is_empty() {
            return;
        }
        match self.steps.last_mut() {
            Some(Step::Type(t)) if !t.contains('\n') => t.push_str(text),
            _ => self.steps.push(Step::Type(text.to_string())),
        }
    }

    pub fn command(&mut self, id: &str) {
        if self.on && !NOT_RECORDED.contains(&id) {
            self.steps.push(Step::Command(id.to_string(), Value::Null));
        }
    }
}

/// How often a macro plays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Times {
    Count(usize),
    UntilEnd,
}

/// Where the caret is, for playing to the end of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub line: usize,
    pub col: usize,
    pub last_line: bool,
    /// At the end of an empty last line.
    pub at_end: bool,
}

/// Decides before each round whether there is another one. "Until end" stops when the caret no longer moves, or when a
/// round starts on the last line for the second time (Down cannot leave it).
pub struct Rounds {
    times: Times,
    pub done: usize,
    before: Option<Place>,
}

impl Rounds {
    /// A macro that inserts lines in front of itself never reaches the end.
    const MOST: usize = 1_000_000;

    pub fn new(times: Times) -> Self {
        Self { times, done: 0, before: None }
    }

    pub fn next(&mut self, at: Place) -> bool {
        let go = match self.times {
            Times::Count(n) => self.done < n,
            Times::UntilEnd => {
                let stuck = self.before.is_some_and(|b| (b.line, b.col) == (at.line, at.col) || (at.last_line && b.line == at.line));
                self.before = Some(at);
                !at.at_end && !stuck && self.done < Self::MOST
            }
        };
        self.done += usize::from(go);
        go
    }
}

/// Command ids of the keys that have no command of their own in the menus (the names Monaco uses).
const KEYS: [(&str, EditCmd); 28] = [
    ("cursorLeft", EditCmd::Move(Motion::Left, false)),
    ("cursorRight", EditCmd::Move(Motion::Right, false)),
    ("cursorUp", EditCmd::Move(Motion::Up, false)),
    ("cursorDown", EditCmd::Move(Motion::Down, false)),
    ("cursorHome", EditCmd::Move(Motion::LineStart, false)),
    ("cursorEnd", EditCmd::Move(Motion::LineEnd, false)),
    ("cursorPageUp", EditCmd::Move(Motion::PageUp(0), false)),
    ("cursorPageDown", EditCmd::Move(Motion::PageDown(0), false)),
    ("cursorLeftSelect", EditCmd::Move(Motion::Left, true)),
    ("cursorRightSelect", EditCmd::Move(Motion::Right, true)),
    ("cursorUpSelect", EditCmd::Move(Motion::Up, true)),
    ("cursorDownSelect", EditCmd::Move(Motion::Down, true)),
    ("cursorHomeSelect", EditCmd::Move(Motion::LineStart, true)),
    ("cursorEndSelect", EditCmd::Move(Motion::LineEnd, true)),
    ("cursorWordStartLeft", EditCmd::Move(Motion::WordLeft, false)),
    ("cursorWordEndRight", EditCmd::Move(Motion::WordRight, false)),
    ("cursorWordStartLeftSelect", EditCmd::Move(Motion::WordLeft, true)),
    ("cursorWordEndRightSelect", EditCmd::Move(Motion::WordRight, true)),
    ("cursorTop", EditCmd::Move(Motion::DocStart, false)),
    ("cursorBottom", EditCmd::Move(Motion::DocEnd, false)),
    ("cursorTopSelect", EditCmd::Move(Motion::DocStart, true)),
    ("cursorBottomSelect", EditCmd::Move(Motion::DocEnd, true)),
    ("deleteLeft", EditCmd::Backspace),
    ("deleteRight", EditCmd::Delete),
    ("deleteWordLeft", EditCmd::DeleteWordLeft),
    ("deleteWordRight", EditCmd::DeleteWordRight),
    ("tab", EditCmd::Tab),
    ("removeSecondaryCursors", EditCmd::Escape),
];

pub fn key_id(cmd: EditCmd) -> Option<&'static str> {
    KEYS.iter().find(|(_, c)| *c == cmd).map(|(id, _)| *id)
}

pub fn key_command(id: &str) -> Option<EditCmd> {
    KEYS.iter().find(|(k, _)| *k == id).map(|(_, c)| *c)
}

/// A saved macro as the store keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub group: Option<String>,
    pub steps: Vec<Step>,
    pub raw: Value,
}

pub fn saved(store: &Value) -> Vec<Saved> {
    let one = |m: &Value| Some(Saved { name: m["name"].as_str()?.to_string(), group: m["group"].as_str().map(String::from), steps: m["steps"].as_array()?.iter().filter_map(Step::parse).collect(), raw: m.clone() });
    store["macros"].as_array().into_iter().flatten().filter_map(one).collect()
}

/// The name in the command id `macro.run.<slug>`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(id: &str) -> Step {
        Step::Command(id.into(), Value::Null)
    }

    #[test]
    fn typing_is_joined_and_macro_commands_are_left_out() {
        let mut r = Recorder::default();
        r.typed("ignored");
        r.command("x");
        r.start();
        r.command("cursorHome");
        r.typed("/");
        r.typed("/ ");
        r.typed("");
        r.command("cursorDown");
        NOT_RECORDED.iter().for_each(|id| r.command(id));
        r.typed("a\n");
        r.typed("b");
        assert_eq!(r.stop(), [cmd("cursorHome"), Step::Type("// ".into()), cmd("cursorDown"), Step::Type("a\n".into()), Step::Type("b".into())]);
        assert!(!r.on);
    }

    #[test]
    fn steps_in_the_store_and_in_words() {
        let list = [json!({"t": "type", "text": "a\nb"}), json!({"t": "cmd", "id": "x", "args": {"a": 1}}), json!({"t": "cmd", "id": "y"})];
        let steps: Vec<Step> = list.iter().filter_map(Step::parse).collect();
        assert_eq!(steps.iter().map(Step::to_json).collect::<Vec<_>>(), list);
        assert_eq!(steps.iter().map(Step::describe).collect::<Vec<_>>(), ["Type \"a⏎b\"", "Command x {\"a\":1}", "Command y"]);
        assert!(Step::parse(&json!({"t": "?"})).is_none() && Step::parse(&json!({})).is_none());
        let s = saved(&json!({"macros": [{"name": "My Macro", "steps": [{"t": "cmd", "id": "y"}], "group": "G", "created": 5}, {"bad": 1}]}));
        assert_eq!((s.len(), s[0].name.as_str(), s[0].group.as_deref(), s[0].raw["created"].as_u64()), (1, "My Macro", Some("G"), Some(5)));
        assert_eq!(slug("My  Macro: 2"), "my-macro-2");
        assert_eq!(key_command(key_id(EditCmd::Backspace).unwrap()), Some(EditCmd::Backspace));
        assert_eq!((key_id(EditCmd::Undo), key_command("nope")), (None, None));
    }

    /// Plays "Home, type, Down" on a document without a line break at its end.
    fn play_down(lines: usize, times: Times) -> usize {
        let mut r = Rounds::new(times);
        let (mut line, mut col) = (0, 0);
        while r.next(Place { line, col, last_line: line + 1 == lines, at_end: false }) {
            col = 3;
            if line + 1 < lines {
                line += 1;
            } else {
                col = 9;
            }
        }
        r.done
    }

    #[test]
    fn rounds() {
        assert_eq!(play_down(3, Times::Count(5)), 5);
        assert_eq!(play_down(3, Times::UntilEnd), 3, "stops on the last line although the caret still moves in it");
        let still = Place { line: 0, col: 0, last_line: false, at_end: false };
        let mut r = Rounds::new(Times::UntilEnd);
        assert!(r.next(still) && !r.next(still), "stops when the caret does not move");
        assert!(!Rounds::new(Times::UntilEnd).next(Place { at_end: true, ..still }));
    }
}
