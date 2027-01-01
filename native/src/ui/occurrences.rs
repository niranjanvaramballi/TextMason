//! The name at the caret marked wherever else it is used: what the language server says, else the same whole word.
use super::workbench::Workbench;
use crate::document::Document;
use gpui::{Context, Task};
use serde_json::json;
use std::ops::Range;
use std::time::Duration;

/// How long the caret has to rest before the server is asked.
const DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, PartialEq)]
struct Name {
    doc: u64,
    version: u64,
    range: Range<usize>,
}

#[derive(Default)]
pub struct Occurrences {
    name: Option<Name>,
    /// The server's answer, in the order of the text; `None` when words are compared.
    known: Option<Vec<Range<usize>>>,
    /// Nothing is marked while the server is asked.
    asking: Option<Task<()>>,
}

/// Where `word` stands on its own in part of a text.
fn same_words(doc: &Document, word: &[char], part: Range<usize>) -> Vec<Range<usize>> {
    let rope = doc.model.rope();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let text: Vec<char> = rope.slice(part.clone()).chars().collect();
    let free = |p: Option<usize>| p.and_then(|p| rope.get_char(p)).is_none_or(|c| !is_word(c));
    let starts = (0..(text.len() + 1).saturating_sub(word.len())).filter(|i| text[*i..].starts_with(word));
    starts.map(|i| part.start + i..part.start + i + word.len()).filter(|r| free(r.start.checked_sub(1)) && free(Some(r.end))).collect()
}

impl Workbench {
    /// Before every frame: notice when the caret is on another name.
    pub(super) fn occurrences_sync(&mut self, cx: &mut Context<Self>) {
        let name = self.state.doc().and_then(|d| {
            let (m, s) = (&d.doc.model, d.doc.model.primary());
            let range = m.word_at(s.head);
            let on_it = m.selections().len() == 1 && !range.is_empty() && (s.is_empty() || s.range() == range);
            let on_it = on_it && !d.doc.is_keyword(m.rope().char_to_byte(range.start));
            on_it.then(|| Name { doc: d.id, version: m.version(), range })
        });
        if name == self.lsp.occurrences.name {
            return;
        }
        self.lsp.occurrences = Occurrences { name: name.clone(), ..Default::default() };
        let Some(name) = name.filter(|n| self.can(n.doc, "documentHighlightProvider")) else { return };
        self.lsp.occurrences.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DELAY).await;
            let asked = this.update(cx, |w, cx| {
                let at = w.state.doc()?.doc.model.utf16_pos(name.range.start);
                w.lsp_request(name.doc, "textDocument/documentHighlight", json!({ "position": { "line": at.0, "character": at.1 } }), cx)
            });
            let answer = match asked {
                Ok(Some(rx)) => rx.await.ok().and_then(Result::ok).unwrap_or_default(),
                _ => Default::default(),
            };
            let _ = this.update(cx, |w, cx| {
                // the text may have changed since the last frame, which is what notices it
                let Some(d) = w.state.doc().filter(|d| d.id == name.doc && d.doc.model.version() == name.version) else { return };
                if w.lsp.occurrences.name.as_ref() != Some(&name) {
                    return;
                }
                let m = &d.doc.model;
                let place = |p: &serde_json::Value| Some(m.pos_from_utf16(p["line"].as_u64()? as usize, p["character"].as_u64()? as usize));
                let mut known: Vec<Range<usize>> = answer.as_array().into_iter().flatten().filter_map(|h| Some(place(&h["range"]["start"])?..place(&h["range"]["end"])?)).collect();
                known.sort_by_key(|r| r.start);
                w.lsp.occurrences.known = (!known.is_empty()).then_some(known);
                w.lsp.occurrences.asking = None;
                cx.notify();
            });
        }));
    }

    /// Every marked place in the active document.
    pub fn marked_occurrences(&self) -> Vec<Range<usize>> {
        self.state.doc().map(|d| self.occurrences_in(d.id, 0..d.doc.model.len_chars())).unwrap_or_default()
    }

    /// The marked places in part of a document.
    pub(super) fn occurrences_in(&self, id: u64, part: Range<usize>) -> Vec<Range<usize>> {
        let o = &self.lsp.occurrences;
        let Some(n) = o.name.as_ref().filter(|n| n.doc == id && o.asking.is_none()) else { return vec![] };
        let Some(d) = self.state.doc().filter(|d| d.id == id && d.doc.model.version() == n.version) else { return vec![] };
        match &o.known {
            Some(k) => k.iter().filter(|r| r.start < part.end && r.end > part.start).cloned().collect(),
            None => same_words(&d.doc, &d.doc.model.slice(n.range.clone()).chars().collect::<Vec<_>>(), part),
        }
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "occurrences_tests.rs"]
mod tests;
