//! Words of the open documents for the completion list, when no language server knows the language.
use super::workbench::Workbench;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Bigger documents are not searched for words.
const MAX_CHARS: usize = 1 << 20;
const MAX_WORDS: usize = 5_000;
const MIN_LETTERS: usize = 3;

impl Workbench {
    /// Completion items, in the form servers use, from the documents in the active one's language.
    pub(super) fn word_items(&self) -> Vec<Value> {
        let Some(d) = self.state.doc().filter(|d| !d.doc.model.read_only) else { return vec![] };
        let m = &d.doc.model;
        let here = m.word_at(m.primary().head);
        let typed = m.slice(here.start..m.primary().head.max(here.start));
        let mut words = BTreeSet::new();
        for x in self.state.docs.iter().filter(|x| x.doc.mode.id == d.doc.mode.id && x.doc.model.len_chars() <= MAX_CHARS) {
            let text = x.doc.model.text();
            words.extend(text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| w.chars().count() >= MIN_LETTERS && !w.starts_with(|c: char| c.is_ascii_digit())).map(String::from));
            if words.len() > MAX_WORDS {
                break;
            }
        }
        // the word that is being typed is no suggestion
        words.remove(&typed);
        words.remove(&m.slice(here));
        words.into_iter().take(MAX_WORDS).map(|w| json!({ "label": w, "kind": 1, "textmason": true })).collect()
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "completions_tests.rs"]
mod tests;
