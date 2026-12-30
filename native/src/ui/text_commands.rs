//! The Text menu and the transforming commands of the Edit menu: [`crate::text`] applied to the selections, the lines
//! they touch, or the whole document. Every command is one undo step.
use super::quick_pick::PickItem;
use super::workbench::Workbench;
use crate::document::{Diagnostic, Severity};
use crate::editor::Reach;
use crate::form::Form;
use crate::text::tools::{self, SortKey, SortOptions};
use crate::text::{convert, hash, json, paragraphs, sql, xml};
use gpui::{ClipboardItem, Context};
use serde_json::Value;

/// Characters Insert Special Character offers.
const SPECIAL: &str = "©®™°±×÷€£¥¢§¶•…–—‘’“”«»¿¡µπΩ∞≈≠≤≥√∑∆←↑→↓↔⇒✓✗★☆♠♣♥♦¼½¾¹²³ÀÁÂÄÅÆÇÈÉÊËÌÍÎÏÑÒÓÔÖØÙÚÛÜßàáâäåæçèéêëìíîïñòóôöøùúûüÿ";
/// Source of the marks "Validate" sets.
const VALIDATOR: &str = "validate";

/// What happens without a selection.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Alone {
    Whole,
    Word,
    Nothing,
}

/// Text commands without questions, by the names the menu uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextOp {
    Upper,
    Lower,
    Title,
    Sentence,
    Invert,
    SortAscending,
    SortDescending,
    RemoveDuplicates,
    RemoveConsecutiveDuplicates,
    DeleteBlankLines,
    Reverse,
    Shuffle,
    TrimTrailing,
    TrimLeading,
    TrimBoth,
    TabsToSpaces,
    SpacesToTabs,
    JoinWithSpaces,
    Base64Encode,
    Base64Decode,
    UrlEncodeFull,
    UrlEncodeSelective,
    UrlDecode,
    HtmlEncode,
    HtmlDecode,
    JsonEscape,
    JsonUnescape,
    JsonPretty,
    JsonMinify,
    XmlPretty,
    SqlFormat,
}

impl TextOp {
    fn scope(self) -> (Reach, Alone) {
        use TextOp::*;
        match self {
            Upper | Lower | Title | Invert => (Reach::Selection, Alone::Word),
            Sentence => (Reach::Selection, Alone::Nothing),
            JoinWithSpaces => (Reach::Lines, Alone::Nothing),
            SortAscending | SortDescending | RemoveDuplicates | RemoveConsecutiveDuplicates | DeleteBlankLines | Reverse | Shuffle | TrimTrailing | TrimLeading | TrimBoth => (Reach::Lines, Alone::Whole),
            _ => (Reach::Selection, Alone::Whole),
        }
    }

    pub fn run(self, t: &str, tab: usize) -> Result<String, String> {
        use TextOp::*;
        Ok(match self {
            Upper => t.to_uppercase(),
            Lower => t.to_lowercase(),
            Title => tools::title_case(t),
            Sentence => tools::sentence_case(t),
            Invert => tools::invert_case(t),
            SortAscending => tools::sort_lines(t, &SortOptions::default()),
            SortDescending => tools::sort_lines(t, &SortOptions { descending: true, ..Default::default() }),
            RemoveDuplicates => tools::remove_duplicates(t),
            RemoveConsecutiveDuplicates => tools::remove_consecutive_duplicates(t),
            DeleteBlankLines => tools::delete_blank_lines(t),
            Reverse => tools::reverse_lines(t),
            Shuffle => tools::shuffle_lines(t, random_below),
            TrimTrailing => tools::trim_trailing(t),
            TrimLeading => tools::trim_leading(t),
            TrimBoth => tools::trim_both(t),
            TabsToSpaces => tools::tabs_to_spaces(t, tab),
            SpacesToTabs => tools::spaces_to_tabs(t, tab),
            JoinWithSpaces => tools::join_lines(t, " "),
            Base64Encode => tools::base64_encode(t),
            Base64Decode => tools::base64_decode(t)?,
            UrlEncodeFull => tools::url_encode_full(t),
            UrlEncodeSelective => tools::url_encode_selective(t),
            UrlDecode => tools::url_decode(t)?,
            HtmlEncode => tools::html_encode(t),
            HtmlDecode => tools::html_decode(t)?,
            JsonEscape => tools::json_escape(t),
            JsonUnescape => tools::json_unescape(t)?,
            JsonPretty => json::pretty(t, tab)?,
            JsonMinify => json::minify(t)?,
            XmlPretty => xml::pretty(t, &" ".repeat(tab)),
            SqlFormat => {
                let out = sql::format(t, &" ".repeat(tab), true);
                if t.ends_with('\n') { out } else { out.trim_end_matches('\n').to_string() }
            }
        })
    }
}

fn random_below(n: usize) -> usize {
    let mut b = [0; 8];
    // without random numbers the lines keep their order, which is better than failing
    if getrandom::fill(&mut b).is_err() { n - 1 } else { (u64::from_le_bytes(b) % n as u64) as usize }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Md5,
    Sha1,
    Sha256,
}

impl Workbench {
    /// Apply `f` to the selections (or their lines), or to what `alone` says when nothing is selected.
    pub fn transform(&mut self, reach: Reach, alone: Alone, f: impl Fn(&str) -> Result<String, String>, cx: &mut Context<Self>) {
        let Some(m) = self.state.doc().map(|d| &d.doc.model) else { return };
        let ranges = m.reach(reach);
        let whole = ranges.is_empty() && alone == Alone::Whole;
        let ranges = match alone {
            _ if whole => vec![0..m.len_chars()],
            Alone::Word if ranges.is_empty() => m.word_under_caret().into_iter().collect(),
            _ => ranges,
        };
        let new: Result<Vec<_>, String> = ranges.into_iter().map(|r| Ok((r.clone(), f(&m.slice(r))?))).collect();
        match new {
            Err(e) => self.report(e, true, cx),
            Ok(mut new) => {
                let selected = self.state.doc().is_some_and(|d| d.doc.model.has_selection());
                self.change(cx, |d| {
                    if whole {
                        // line by line, so carets, bookmarks and folds stay with the lines that did not change
                        d.model.replace_all_text(&new.remove(0).1);
                    } else if selected {
                        d.model.replace_ranges(new);
                    } else {
                        d.model.apply_edits(new);
                    }
                });
            }
        }
    }

    pub fn text_op(&mut self, op: TextOp, cx: &mut Context<Self>) {
        let (reach, alone) = op.scope();
        let tab = self.tab_size();
        self.transform(reach, alone, |t| op.run(t, tab), cx);
    }

    fn tab_size(&self) -> usize {
        self.state.doc().map_or(4, |d| d.doc.model.tab_size)
    }

    /// The selected text, or all of it.
    pub(super) fn selected_or_all(&self) -> Option<String> {
        let m = &self.state.doc()?.doc.model;
        let parts: Vec<String> = m.reach(Reach::Selection).into_iter().map(|r| m.slice(r)).collect();
        Some(if parts.is_empty() { m.text() } else { parts.join("\n") })
    }

    // ---- lines

    /// A new line above or below. In a text box of another view Ctrl+Enter means what that view makes of it.
    pub fn insert_line(&mut self, below: bool, window: &gpui::Window, cx: &mut Context<Self>) {
        if self.focus_handle.is_focused(window) {
            self.change(cx, |d| d.model.insert_line(below));
        } else {
            cx.propagate();
        }
    }

    /// Join the selected lines, or the next line to the caret's.
    pub fn join_lines(&mut self, cx: &mut Context<Self>) {
        if self.state.doc().is_some_and(|d| d.doc.model.has_selection()) {
            self.transform(Reach::Lines, Alone::Nothing, |t| Ok(tools::join_lines(t, "")), cx);
        } else {
            self.change(cx, |d| d.model.join_next_line());
        }
    }

    pub fn split_lines(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let width: usize = f.input("Maximum line width", "80").await?.parse().ok().filter(|w| *w > 0)?;
            f.update(|w, cx| w.transform(Reach::Lines, Alone::Whole, |t| Ok(tools::split_lines_at(t, width)), cx))
        });
    }

    pub fn align_lines(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let token = f.input("Align the selected lines on this text", "=").await?;
            f.update(|w, cx| w.transform(Reach::Lines, Alone::Nothing, |t| Ok(tools::align_on(t, &token)), cx))
        });
    }

    pub fn sort_dialog(&mut self, cx: &mut Context<Self>) {
        let options = |o: &[(&str, &str)]| o.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let keys = options(&[("none", "(none)"), ("whole", "Whole line"), ("column", "Column range a-b"), ("field", "Delimited field n")]);
        let form = Form::new("Sort Lines", "Sort")
            .detail("Sorts the selected lines, or the whole document when nothing is selected.")
            .choice("order", "Order", "asc", options(&[("asc", "Ascending"), ("desc", "Descending")]))
            .text("delimiter", "Field delimiter", ",")
            .hint("Use \\t for tab")
            .choice("k1", "Key 1", "whole", keys.clone())
            .text("p1", "Key 1 parameter (such as 5-10 or 2)", "")
            .choice("k2", "Key 2", "none", keys.clone())
            .text("p2", "Key 2 parameter", "")
            .choice("k3", "Key 3", "none", keys)
            .text("p3", "Key 3 parameter", "")
            .check("numeric", "Numeric comparison", false)
            .check("case", "Case sensitive", false)
            .check("unique", "Remove duplicates", false);
        self.flow(cx, |f| async move {
            let a = f.form(form).await?;
            let keys = [("k1", "p1"), ("k2", "p2"), ("k3", "p3")].iter().filter_map(|(k, p)| sort_key(a.text(k), a.text(p), a.text("delimiter"))).collect();
            let o = SortOptions { descending: a.text("order") == "desc", numeric: a.checked("numeric"), case_sensitive: a.checked("case"), unique: a.checked("unique"), keys };
            f.update(|w, cx| w.transform(Reach::Lines, Alone::Whole, |t| Ok(tools::sort_lines(t, &o)), cx))
        });
    }

    pub fn toggle_block_comment(&mut self, cx: &mut Context<Self>) {
        match self.state.doc().and_then(|d| d.doc.block_comment()) {
            Some((open, close)) => self.change(cx, |d| d.model.toggle_block_comment(&open, &close)),
            None => self.report("This language has no block comments", false, cx),
        }
    }

    pub fn toggle_block_select(&mut self, cx: &mut Context<Self>) {
        self.state.look.end_box();
        self.state.look.block_select = !self.state.look.block_select;
        cx.notify();
    }

    // ---- paragraphs

    pub fn reflow(&mut self, cx: &mut Context<Self>) {
        let (column, tab) = (self.ed.settings["editor.wordWrapColumn"].as_u64().unwrap_or(80).max(1) as usize, self.tab_size());
        self.paragraph(|t| paragraphs::reflow(t, column, tab), cx);
    }

    pub fn join_paragraphs(&mut self, cx: &mut Context<Self>) {
        self.paragraph(paragraphs::join, cx);
    }

    fn paragraph(&mut self, f: impl Fn(&str) -> String, cx: &mut Context<Self>) {
        let Some(m) = self.state.doc().map(|d| &d.doc.model) else { return };
        let Some(r) = m.paragraph() else { return self.report("Place the cursor in a paragraph or select lines.", false, cx) };
        let old = m.slice(r.clone());
        let new = f(&old);
        if new != old {
            self.change(cx, |d| d.model.apply_edits(vec![(r, new)]));
        }
    }

    // ---- inserting

    /// The same text at every caret, in place of the selections.
    pub fn insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.change(cx, |d| d.model.insert_each(|_| text.to_string()));
    }

    pub fn insert_date_time(&mut self, cx: &mut Context<Self>) {
        let items = convert::date_formats(chrono::Local::now()).into_iter().map(|f| PickItem::new(f.clone(), "", f)).collect();
        self.flow(cx, |f| async move {
            let t = f.pick("Insert date/time format", items).await?.text();
            f.update(|w, cx| w.insert_text(&t, cx))
        });
    }

    pub fn insert_file(&mut self, cx: &mut Context<Self>) {
        self.flow(cx, |f| async move {
            let path = f.choose_file().await?;
            match f.call("fs:readText", vec![serde_json::json!(path.to_string_lossy())]).await {
                Ok(Value::String(t)) => f.update(|w, cx| w.insert_text(&t, cx)),
                Ok(_) => f.fail("This is not a text file").into(),
                Err(e) => f.fail(e).into(),
            }
        });
    }

    pub fn insert_character(&mut self, cx: &mut Context<Self>) {
        let code = |c: char| format!("U+{:04X}", c as u32);
        let mut items = vec![PickItem::new("Other character by its code…", "U+XXXX", "")];
        items.extend(SPECIAL.chars().map(|c| PickItem::new(format!("{c}   {}", code(c)), "", c.to_string())));
        self.flow(cx, |f| async move {
            let mut t = f.pick("Pick a character", items).await?.text();
            if t.is_empty() {
                let typed = f.input("Code of the character (such as U+2192)", "U+").await?;
                let hex = typed.trim_start_matches(['U', 'u']).trim_start_matches('+');
                let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) else {
                    f.fail(format!("{typed} is not a character"));
                    return None;
                };
                t = c.to_string();
            }
            f.update(|w, cx| w.insert_text(&t, cx))
        });
    }

    pub fn column_editor(&mut self, cx: &mut Context<Self>) {
        if self.state.doc().is_none() {
            return;
        }
        let options = |o: &[(&str, &str)]| o.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let form = Form::new("Column Editor", "Insert")
            .detail("Inserts at every cursor or column selection. With one caret, inserts at that column on every line down to the end of the selection or the document.")
            .choice("mode", "Insert", "number", options(&[("number", "Numbers"), ("text", "Text")]))
            .text("text", "Text to insert", "")
            .text("start", "Initial number", "1")
            .text("step", "Increase by", "1")
            .text("pad", "Pad to width (0 = none)", "0")
            .choice("radix", "Format", "10", options(&[("10", "Decimal"), ("16", "Hex"), ("8", "Octal"), ("2", "Binary")]));
        self.flow(cx, |f| async move {
            let a = f.form(form).await?;
            let number = |id: &str| a.trimmed(id).parse::<i64>().ok();
            let (Some(start), Some(step), Some(pad)) = (number("start"), number("step"), number("pad").filter(|p| (0..=1000).contains(p))) else {
                f.fail("Initial number, increase and width must be whole numbers");
                return None;
            };
            let s = tools::Sequence { start, step, pad: pad as usize, radix: a.text("radix").parse().unwrap_or(10) };
            let text = (a.text("mode") == "text").then(|| a.text("text").to_string());
            f.update(|w, cx| {
                w.change(cx, |d| {
                    let n = d.model.column_len();
                    d.model.insert_column(text.map_or_else(|| tools::column_sequence(n, s), |t| vec![t; n]));
                })
            })
        });
    }

    // ---- hashes, conversions, checks

    pub fn hash_to_clipboard(&mut self, h: Hash, cx: &mut Context<Self>) {
        let Some(text) = self.selected_or_all() else { return };
        // hashes are about the bytes a file would have
        let (name, sum) = match h {
            Hash::Md5 => ("MD5", hash::md5(text.as_bytes())),
            Hash::Sha1 => ("SHA-1", hash::sha1(text.as_bytes())),
            Hash::Sha256 => ("SHA-256", hash::sha256(text.as_bytes())),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(sum.clone()));
        self.report(format!("{name}: {sum} (copied)"), false, cx);
    }

    pub fn insert_uuid(&mut self, cx: &mut Context<Self>) {
        let mut error = None;
        self.change(cx, |d| {
            d.model.insert_each(|old| {
                convert::uuid().unwrap_or_else(|e| {
                    error = Some(e);
                    old.to_string()
                })
            })
        });
        if let Some(e) = error {
            self.report(e, true, cx);
        }
    }

    pub fn convert_timestamp(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.state.doc().map(|d| &d.doc.model) else { return };
        let text = self.selected_or_all().unwrap_or_default();
        if !m.has_selection() || text.trim().is_empty() {
            self.insert_text(&chrono::Local::now().timestamp().to_string(), cx);
            return self.report("Inserted the current Unix time. Select a timestamp or date to convert it.", false, cx);
        }
        match convert::timestamp(&text) {
            Ok(c) => {
                self.transform(Reach::Selection, Alone::Nothing, |_| Ok(c.text.clone()), cx);
                self.report(c.note, false, cx);
            }
            Err(e) => self.report(e, true, cx),
        }
    }

    /// JSON to XML or back, in a new document.
    pub fn convert_to_new(&mut self, to_xml: bool, cx: &mut Context<Self>) {
        let (Some(text), tab) = (self.selected_or_all(), self.tab_size()) else { return };
        let out = if to_xml { xml::from_json(&text, &" ".repeat(tab)) } else { xml::to_json(&text, tab) };
        match out {
            Ok(t) => self.new_with(&t, Some(if to_xml { "x.xml" } else { "x.json" }), cx),
            Err(e) => self.report(e, true, cx),
        }
    }

    pub fn validate(&mut self, as_json: bool, cx: &mut Context<Self>) {
        let Some(text) = self.state.doc().map(|d| d.doc.model.text()) else { return };
        let name = if as_json { "JSON" } else { "XML" };
        let result = if as_json {
            json::parse(&text).map(|_| ()).map_err(|p| {
                let (l, c) = p.line_col(&text);
                (p.message, l, c)
            })
        } else {
            xml::check(&text)
        };
        if let Some(d) = self.state.doc_mut() {
            d.doc.diagnostics.retain(|x| x.source != VALIDATOR);
        }
        let Err((message, line, col)) = result else { return self.report(format!("{name} is valid."), false, cx) };
        self.go_to(line - 1, col - 1, cx);
        if let Some(d) = self.state.doc_mut() {
            let at = d.doc.model.primary().head;
            d.doc.diagnostics.push(Diagnostic { range: at..at, severity: Severity::Error, message: message.clone(), source: VALIDATOR.into() });
        }
        self.report(format!("{name} error at line {line}, column {col}: {message}"), true, cx);
    }
}

fn sort_key(kind: &str, param: &str, delimiter: &str) -> Option<SortKey> {
    let mut numbers = param.split(['-', ':', ',', ' ']).map(|n| n.trim().parse::<usize>().ok().filter(|n| *n > 0));
    match kind {
        "whole" => Some(SortKey::Whole),
        "column" => Some(SortKey::Column(numbers.next().flatten().unwrap_or(1), numbers.next().flatten())),
        "field" => {
            let d = delimiter.replace("\\t", "\t");
            Some(SortKey::Field(if d.is_empty() { ",".into() } else { d }, numbers.next().flatten().unwrap_or(1)))
        }
        _ => None,
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "text_commands_tests.rs"]
mod tests;
