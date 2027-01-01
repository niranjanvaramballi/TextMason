//! Spell check: words that are not in the dictionary get a wavy line, in prose everywhere and in code inside comments
//! and strings. Only the lines on screen and some around them are checked, when typing or scrolling pauses.
use super::flow::Flow;
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::document::Document;
use crate::spell_words::{inline_code, is_prose, words};
use gpui::{Context, Task};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::Duration;

const PAUSE: Duration = Duration::from_millis(400);
/// Lines checked above and below the window.
const MARGIN: usize = 50;
const MAX_CHARS: usize = 5_000_000;

#[derive(Default)]
pub struct Spelling {
    /// Words asked about: true when they are right.
    known: HashMap<String, bool>,
    ignored: HashSet<String>,
    /// Document, version and first line on screen of each group at the last check.
    checked: Vec<(u64, u64, usize)>,
    timer: Option<Task<()>>,
}

/// The words of some lines with their character ranges in the document.
fn words_in(doc: &Document, lines: Range<usize>) -> Vec<(String, Range<usize>)> {
    let prose = is_prose(&doc.mode.id);
    let rope = doc.model.rope();
    let mut out = vec![];
    for l in lines {
        let start = rope.line_to_char(l);
        let line = doc.model.line(l);
        let code = if doc.mode.id == "markdown" { inline_code(&line) } else { vec![] };
        for (w, r) in words(&line) {
            if code.iter().any(|c| c.contains(&r.start)) {
                continue;
            }
            let r = start + r.start..start + r.end;
            let byte = rope.char_to_byte(r.start);
            if if prose { !doc.in_code_block(byte) } else { doc.is_literal(byte) } {
                out.push((w, r));
            }
        }
    }
    out
}

impl Workbench {
    fn spelling_on(&self) -> bool {
        self.ed.settings["spell.enabled"] != false
    }

    /// Per-frame upkeep: check again once the text or the lines on screen have been the same for a moment.
    pub(super) fn spelling_sync(&mut self, cx: &mut Context<Self>) {
        if !self.spelling_on() {
            self.ed.spelling.checked.clear();
            return self.state.docs.iter_mut().for_each(|d| d.doc.misspelled.clear());
        }
        if self.ed.spelling.timer.is_none() && self.lines_on_screen() != self.ed.spelling.checked {
            self.ed.spelling.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PAUSE).await;
                let _ = this.update(cx, |w, cx| {
                    w.ed.spelling.timer = None;
                    w.check_spelling(cx);
                });
            }));
        }
    }

    fn lines_on_screen(&self) -> Vec<(u64, u64, usize)> {
        (0..self.state.groups.list.len()).filter_map(|g| self.state.shown_in(g)).map(|(d, v)| (d.id, d.doc.model.version(), v.view.at_row(v.scroll_top as usize, d.doc.model.rope()).0)).collect()
    }

    pub(super) fn check_spelling(&mut self, cx: &mut Context<Self>) {
        let now = self.lines_on_screen();
        self.ed.spelling.checked.clone_from(&now);
        let rows = self.state.viewport_lines.max(self.state.groups.other_size.0);
        let mut found: Vec<(u64, u64, Vec<(String, Range<usize>)>)> = vec![];
        for (id, version, top) in now {
            let Some(d) = self.state.index_of(id).map(|i| &self.state.docs[i].doc).filter(|d| d.model.len_chars() <= MAX_CHARS && !d.scratch) else { continue };
            let list = words_in(d, top.saturating_sub(MARGIN)..(top + rows + MARGIN).min(d.model.line_count()));
            match found.iter_mut().find(|f| f.0 == id) {
                Some(f) => f.2.extend(list),
                None => found.push((id, version, list)),
            }
        }
        let s = &self.ed.spelling;
        let mut unknown: Vec<String> = found.iter().flat_map(|f| &f.2).map(|w| &w.0).filter(|w| !s.known.contains_key(*w) && !s.ignored.contains(*w)).cloned().collect();
        unknown.sort_unstable();
        unknown.dedup();
        if unknown.is_empty() {
            return self.mark_misspelled(found, cx);
        }
        let svc = self.services.clone();
        cx.spawn(async move |this, cx| {
            let bad = svc.call("spell:check", vec![json!(unknown)]).await;
            let _ = this.update(cx, |w, cx| {
                // without a dictionary nothing is marked
                let bad: HashSet<String> = bad.unwrap_or(Value::Null).as_array().into_iter().flatten().filter_map(|b| b.as_str().map(String::from)).collect();
                w.ed.spelling.known.extend(unknown.into_iter().map(|u| (!bad.contains(&u), u)).map(|(ok, u)| (u, ok)));
                w.mark_misspelled(found, cx);
            });
        })
        .detach();
    }

    fn mark_misspelled(&mut self, found: Vec<(u64, u64, Vec<(String, Range<usize>)>)>, cx: &mut Context<Self>) {
        let on = self.spelling_on();
        for (id, version, list) in found {
            let Some(i) = self.state.index_of(id).filter(|i| on && self.state.docs[*i].doc.model.version() == version) else { continue };
            let s = &self.ed.spelling;
            let mut wrong: Vec<Range<usize>> = list.into_iter().filter(|(w, _)| s.known.get(w) == Some(&false) && !s.ignored.contains(w)).map(|w| w.1).collect();
            wrong.sort_by_key(|r| r.start);
            wrong.dedup();
            if self.state.docs[i].doc.misspelled != wrong {
                self.state.docs[i].doc.misspelled = wrong;
                cx.notify();
            }
        }
    }

    /// The misspelled word at the caret.
    pub(super) fn misspelled_here(&self) -> Option<(String, Range<usize>)> {
        let d = &self.state.doc()?.doc;
        let at = d.model.primary().head;
        let r = d.misspelled.iter().find(|r| r.start <= at && at <= r.end)?.clone();
        Some((d.model.slice(r.clone()), r))
    }

    /// Better spellings for the word at the caret, and what else can be done about it.
    pub fn spelling_suggestions(&mut self, cx: &mut Context<Self>) {
        let (Some((word, range)), Some(id)) = (self.misspelled_here(), self.state.doc().map(|d| d.id)) else { return self.report("The word at the caret is not marked as misspelled", false, cx) };
        self.flow(cx, move |f| async move {
            let items = f.spelling_items(&word).await;
            let v = f.pick_at_caret(format!("“{word}” is not in the dictionary"), items).await?.value;
            f.spelling_chosen(id, &word, range, &v).await
        });
    }

    pub fn add_word_at_caret(&mut self, cx: &mut Context<Self>) {
        let word = self.misspelled_here().map(|w| w.0).or_else(|| self.state.doc().map(|d| d.doc.model.slice(d.doc.model.word_at(d.doc.model.primary().head)))).unwrap_or_default();
        if word.trim().is_empty() {
            return self.report("There is no word at the caret", false, cx);
        }
        self.flow(cx, |f| async move { f.add_word(&word).await });
    }
}

impl Flow {
    pub(super) async fn spelling_items(&self, word: &str) -> Vec<PickItem> {
        let better = self.call("spell:suggest", vec![json!(word)]).await.unwrap_or(Value::Null);
        let mut items: Vec<PickItem> = better.as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| PickItem::new(format!("Change to “{s}”"), "Spelling", json!({ "spelling": s }))).collect();
        items.push(PickItem::new(format!("Add “{word}” to dictionary"), "Spelling", json!({ "spellingAdd": true })));
        items.push(PickItem::new(format!("Ignore “{word}” in this session"), "Spelling", json!({ "spellingIgnore": true })));
        items
    }

    pub(super) async fn spelling_chosen(&self, id: u64, word: &str, range: Range<usize>, choice: &Value) -> Option<()> {
        if choice["spellingAdd"] == true {
            return self.add_word(word).await;
        }
        self.update(|w, cx| {
            if choice["spellingIgnore"] == true {
                w.ed.spelling.ignored.insert(word.to_string());
                return w.check_spelling(cx);
            }
            let (Some(new), Some(i)) = (choice["spelling"].as_str(), w.state.index_of(id)) else { return };
            w.state.activate(i);
            // the text may have changed while the list was open
            if w.state.doc().is_some_and(|d| range.end <= d.doc.model.len_chars() && d.doc.model.slice(range.clone()) == word) {
                w.change(cx, |d| d.model.apply_edits(vec![(range, new.to_string())]));
            }
        })
    }

    async fn add_word(&self, word: &str) -> Option<()> {
        if let Err(e) = self.call("spell:add", vec![json!(word)]).await {
            return self.fail(e).into();
        }
        self.update(|w, cx| {
            w.ed.spelling.known.insert(word.to_string(), true);
            w.check_spelling(cx);
            w.report(format!("Added “{word}” to your dictionary."), false, cx);
        })
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "spell_tests.rs"]
mod tests;
