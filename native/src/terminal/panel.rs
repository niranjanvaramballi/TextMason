//! The terminal panel's view-model: one emulator per tab, keyed by the pty id that tm-term gave it, plus the
//! acknowledgement counts tm-term's flow control expects. No GPUI here.
use super::emulator::{Terminal, DEFAULT_SCROLLBACK};
use std::collections::HashMap;

/// Output may arrive before `pty:create` has answered (the events and the answer travel separately); it is kept
/// here, up to this many bytes per terminal, until the tab exists.
const EARLY_LIMIT: usize = 1 << 20;

#[derive(Default)]
struct Early {
    data: String,
    exit: Option<(Option<i64>, Option<i64>)>,
}

pub struct Tab {
    pub id: u64,
    pub shell: String,
    pub term: Terminal,
    pub exited: bool,
}

impl Tab {
    /// "2: bash", the OSC title when the shell sets one, and "(exited)" once the process is gone.
    pub fn label(&self, index: usize) -> String {
        let name = if self.term.title.is_empty() { self.shell.as_str() } else { self.term.title.as_str() };
        format!("{}: {name}{}", index + 1, if self.exited { " (exited)" } else { "" })
    }
}

/// What the view must send back to tm-term after output arrived.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Feedback {
    /// UTF-16 code units processed: the unit tm-term counts (the web UI acknowledged `text.length`).
    pub ack: u64,
    /// Replies to the program's queries (cursor position, device attributes), to be written to the pty.
    pub reply: Vec<u8>,
}

pub struct Panel {
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    pub visible: bool,
    pub scrollback: usize,
    /// `pty:create` calls still waiting for their answer.
    pub creating: usize,
    early: HashMap<u64, Early>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { tabs: vec![], active: None, visible: false, scrollback: DEFAULT_SCROLLBACK, creating: 0, early: HashMap::new() }
    }
}

impl Panel {
    /// `terminal.scrollback` as the web UI reads it: a non-negative integer, else the default.
    pub fn scrollback_setting(v: &serde_json::Value) -> usize {
        v.as_u64().map_or(DEFAULT_SCROLLBACK, |n| n.min(1_000_000) as usize)
    }

    pub fn begin_create(&mut self) {
        self.creating += 1;
    }

    /// A `pty:create` answered (or failed); output for unknown terminals is no longer worth keeping once none is pending.
    pub fn end_create(&mut self) {
        self.creating = self.creating.saturating_sub(1);
        if self.creating == 0 {
            self.early.clear();
        }
    }

    /// A new tab for a created pty. Returns replies owed to the program for output that arrived early.
    pub fn add(&mut self, id: u64, shell: &str, cols: usize, rows: usize) -> Vec<u8> {
        self.tabs.push(Tab { id, shell: shell.to_string(), term: Terminal::new(cols, rows, self.scrollback), exited: false });
        self.active = Some(self.tabs.len() - 1);
        self.visible = true;
        let Some(early) = self.early.remove(&id) else { return vec![] };
        let reply = self.on_data(id, &early.data).reply;
        if let Some((code, signal)) = early.exit {
            self.on_exit(id, code, signal);
        }
        reply
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|i| self.tabs.get(i))
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    /// `pty:data`: feed the emulator. Output for a tab that was closed is still acknowledged.
    pub fn on_data(&mut self, id: u64, data: &str) -> Feedback {
        let ack = data.encode_utf16().count() as u64;
        let Some(i) = self.index_of(id) else {
            if self.creating > 0 {
                let e = self.early.entry(id).or_default();
                if e.data.len() + data.len() <= EARLY_LIMIT {
                    e.data.push_str(data);
                }
            }
            return Feedback { ack, reply: vec![] };
        };
        let t = &mut self.tabs[i].term;
        t.advance(data.as_bytes());
        Feedback { ack, reply: t.take_responses() }
    }

    /// `pty:exit`: keep the tab and its text, and say how the process ended (like the web UI).
    pub fn on_exit(&mut self, id: u64, code: Option<i64>, signal: Option<i64>) {
        let Some(i) = self.index_of(id) else {
            if self.creating > 0 {
                self.early.entry(id).or_default().exit = Some((code, signal));
            }
            return;
        };
        let tab = &mut self.tabs[i];
        tab.exited = true;
        let code = code.map(|c| format!(" with code {c}")).unwrap_or_default();
        let signal = signal.filter(|s| *s != 0).map(|s| format!(", signal {s}")).unwrap_or_default();
        tab.term.advance(format!("\r\n\x1b[2m[Process exited{code}{signal}]\x1b[0m\r\n").as_bytes());
    }

    /// Remove a tab; the one before it (or the new last one) becomes active.
    pub fn remove(&mut self, id: u64) -> Option<Tab> {
        let i = self.index_of(id)?;
        let tab = self.tabs.remove(i);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(a) if a > i || a == self.tabs.len() => Some(a - 1),
            other => other,
        };
        if self.tabs.is_empty() {
            self.visible = false;
        }
        Some(tab)
    }

    pub fn activate(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = Some(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tabs_track_output_acks_and_replies() {
        let mut p = Panel::default();
        p.add(7, "bash", 20, 4);
        p.add(9, "zsh", 20, 4);
        assert_eq!((p.active, p.visible), (Some(1), true));
        let f = p.on_data(7, "hé😀\x1b[6n");
        assert_eq!(f.ack, "hé😀\x1b[6n".encode_utf16().count() as u64);
        assert_eq!(f.reply, b"\x1b[1;5R");
        assert_eq!(p.tabs[0].term.screen_row(0).text(), "hé😀");
        assert_eq!(p.on_data(99, "abc"), Feedback { ack: 3, reply: vec![] });
        assert_eq!(p.tabs[1].label(1), "2: zsh");
        p.on_data(9, "\x1b]0;vim notes\x07");
        assert_eq!(p.tabs[1].label(1), "2: vim notes");
        p.on_exit(7, Some(130), Some(2));
        assert!(p.tabs[0].exited);
        assert_eq!(p.tabs[0].label(0), "1: bash (exited)");
        assert!(p.tabs[0].term.all_text().contains("[Process exited with code 130, signal 2]"));
        p.on_exit(42, None, None);
    }

    #[test]
    fn output_before_the_create_answer_is_replayed() {
        let mut p = Panel::default();
        p.on_data(1, "dropped");
        p.begin_create();
        p.begin_create();
        assert_eq!(p.on_data(5, "hi\x1b[6n").ack, 6);
        p.on_exit(6, Some(0), None);
        assert_eq!(p.add(5, "sh", 10, 2), b"\x1b[1;3R");
        assert_eq!(p.tabs[0].term.screen_row(0).text(), "hi");
        p.end_create();
        assert_eq!(p.add(6, "sh", 10, 2), Vec::<u8>::new());
        assert!(p.tabs[1].exited);
        p.end_create();
        p.end_create();
        assert_eq!(p.creating, 0);
        p.begin_create();
        p.on_data(7, "x");
        p.end_create();
        assert!(p.add(7, "sh", 10, 2).is_empty());
        assert_eq!(p.tabs[2].term.screen_row(0).text(), "");
        assert_eq!(p.add(1, "sh", 4, 1), Vec::<u8>::new());
        assert_eq!(p.tabs[3].term.screen_row(0).text(), "", "output with no create pending is not kept");
    }

    #[test]
    fn removing_tabs_moves_the_active_one() {
        let mut p = Panel::default();
        for id in 1..=3 {
            p.add(id, "sh", 10, 2);
        }
        p.activate(0);
        assert_eq!(p.active_tab().map(|t| t.id), Some(1));
        p.remove(3);
        assert_eq!(p.active, Some(0));
        p.activate(1);
        p.remove(2);
        assert_eq!(p.active, Some(0));
        p.activate(5);
        assert_eq!(p.active, Some(0));
        p.remove(1);
        assert_eq!((p.active, p.visible), (None, false));
        assert!(p.remove(1).is_none());
        assert!(p.active_tab_mut().is_none());
        p.add(4, "sh", 10, 2);
        p.add(5, "sh", 10, 2);
        p.remove(4);
        assert_eq!(p.active, Some(0));
        p.on_exit(5, None, Some(0));
        assert!(p.tabs[0].term.all_text().ends_with("[Process exited]"));
    }

    #[test]
    fn scrollback_setting_like_the_web_ui() {
        assert_eq!(Panel::scrollback_setting(&json!(500)), 500);
        assert_eq!(Panel::scrollback_setting(&json!(0)), 0);
        assert_eq!(Panel::scrollback_setting(&json!(-3)), DEFAULT_SCROLLBACK);
        assert_eq!(Panel::scrollback_setting(&json!("x")), DEFAULT_SCROLLBACK);
        assert_eq!(Panel::scrollback_setting(&serde_json::Value::Null), DEFAULT_SCROLLBACK);
    }
}
