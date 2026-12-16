//! Document text edits with LSP positions. LSP counts UTF-16 code units, so the text is edited as UTF-16.
use serde_json::Value;

/// A didChange content change: without a range it replaces the whole text.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub range: Option<Value>,
    pub text: String,
}

fn line_starts(t: &[u16]) -> Vec<usize> {
    let mut starts = vec![0];
    let mut i = 0;
    while i < t.len() {
        let c = t[i];
        if c == 13 && t.get(i + 1) == Some(&10) {
            i += 1;
        }
        if c == 13 || c == 10 {
            starts.push(i + 1);
        }
        i += 1;
    }
    starts
}

fn line_end(t: &[u16], starts: &[usize], line: usize) -> usize {
    let mut end = if line + 1 < starts.len() { starts[line + 1] } else { t.len() };
    if end > starts[line] && t[end - 1] == 10 {
        end -= 1;
    }
    if end > starts[line] && t[end - 1] == 13 {
        end -= 1;
    }
    end
}

/// Offset of an LSP position; out-of-range lines and characters clamp to the document or line end as the spec asks.
fn offset_at(t: &[u16], starts: &[usize], line: i64, character: i64) -> usize {
    if line < 0 {
        return 0;
    }
    let line = line as usize;
    if line >= starts.len() {
        return t.len();
    }
    (starts[line].saturating_add(character.max(0) as usize)).min(line_end(t, starts, line))
}

fn position(p: &Value) -> Result<(i64, i64), String> {
    let n = |k: &str| p.get(k).and_then(Value::as_i64).ok_or_else(|| "Invalid position in text change".to_string());
    Ok((n("line")?, n("character")?))
}

/// (start, end) offsets of a Range value.
fn span(t: &[u16], starts: &[usize], range: &Value) -> Result<(usize, usize), String> {
    let (sl, sc) = position(range.get("start").unwrap_or(&Value::Null))?;
    let (el, ec) = position(range.get("end").unwrap_or(&Value::Null))?;
    Ok((offset_at(t, starts, sl, sc), offset_at(t, starts, el, ec)))
}

/// Apply TextEdits that are all relative to the original text. Edits at the same position keep their order.
pub fn apply_text_edits(text: &str, edits: &[(Value, String)]) -> Result<String, String> {
    let t: Vec<u16> = text.encode_utf16().collect();
    let starts = line_starts(&t);
    let mut spans = Vec::with_capacity(edits.len());
    for (i, (range, new_text)) in edits.iter().enumerate() {
        let (s, e) = span(&t, &starts, range)?;
        spans.push((s, e.max(s), i, new_text));
    }
    spans.sort_by_key(|&(s, e, i, _)| (s, e, i));
    if spans.windows(2).any(|w| w[1].0 < w[0].1) {
        return Err("Overlapping text edits".into());
    }
    let mut out: Vec<u16> = Vec::with_capacity(t.len());
    let mut at = 0;
    for (s, e, _, new_text) in spans {
        out.extend_from_slice(&t[at..s]);
        out.extend(new_text.encode_utf16());
        at = e;
    }
    out.extend_from_slice(&t[at..]);
    Ok(String::from_utf16_lossy(&out))
}

/// didChange changes are applied one after another; a change without a range replaces everything.
pub fn apply_content_changes(text: &str, changes: &[Change]) -> Result<String, String> {
    let mut cur = text.to_string();
    for c in changes {
        cur = match &c.range {
            Some(r) => apply_text_edits(&cur, &[(r.clone(), c.text.clone())])?,
            None => c.text.clone(),
        };
    }
    Ok(cur)
}

/// The URIs a WorkspaceEdit touches (`changes` and `documentChanges`; resource operations carry no text edits).
pub fn workspace_edit_uris(edit: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |u: &str| {
        if !out.iter().any(|x| x == u) {
            out.push(u.to_string());
        }
    };
    if let Some(m) = edit.get("changes").and_then(Value::as_object) {
        m.keys().for_each(|k| add(k));
    }
    for dc in edit.get("documentChanges").and_then(Value::as_array).into_iter().flatten() {
        if let Some(td) = dc.get("textDocument") {
            add(td.get("uri").and_then(Value::as_str).unwrap_or(""));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn r(l1: i64, c1: i64, l2: i64, c2: i64) -> Value {
        json!({"start": {"line": l1, "character": c1}, "end": {"line": l2, "character": c2}})
    }
    fn ed(range: Value, t: &str) -> (Value, String) {
        (range, t.to_string())
    }
    fn at(text: &str, line: i64, character: i64) -> usize {
        let t: Vec<u16> = text.encode_utf16().collect();
        offset_at(&t, &line_starts(&t), line, character)
    }

    #[test]
    fn positions_count_utf16_units_and_clamp() {
        let text = "a😀b\r\nxyz\rq\n";
        assert_eq!(at(text, 0, 3), 3);
        assert_eq!(at(text, 0, 99), 4, "clamped before CRLF");
        assert_eq!(at(text, 1, 1), 7);
        assert_eq!(at(text, 1, 50), 9, "clamped before CR");
        assert_eq!(at(text, 2, 1), 11);
        assert_eq!(at(text, 3, 0), 12);
        assert_eq!(at(text, 9, 0), text.encode_utf16().count());
        assert_eq!(at(text, -1, 0), 0);
        assert_eq!(at("ab", 0, -4), 0);
    }

    #[test]
    fn edits_use_original_positions_and_keep_insert_order() {
        assert_eq!(apply_text_edits("foo bar\nfoo", &[ed(r(1, 0, 1, 3), "baz"), ed(r(0, 0, 0, 3), "qux")]).unwrap(), "qux bar\nbaz");
        assert_eq!(apply_text_edits("ab", &[ed(r(0, 1, 0, 1), "X"), ed(r(0, 1, 0, 1), "Y"), ed(r(0, 1, 0, 2), "Z")]).unwrap(), "aXYZ");
        assert_eq!(apply_text_edits("😀x", &[ed(r(0, 2, 0, 3), "y")]).unwrap(), "😀y");
        assert_eq!(apply_text_edits("a\r\nb", &[ed(r(0, 1, 1, 0), " ")]).unwrap(), "a b");
        assert_eq!(apply_text_edits("héllo 日本", &[ed(r(0, 6, 0, 8), "世界")]).unwrap(), "héllo 世界");
        assert_eq!(apply_text_edits("abcd", &[ed(r(0, 0, 0, 2), ""), ed(r(0, 1, 0, 3), "")]).unwrap_err(), "Overlapping text edits");
        assert_eq!(apply_text_edits("ab", &[ed(r(0, 2, 0, 0), "X")]).unwrap(), "abX", "an inverted range is an insert");
        assert!(apply_text_edits("ab", &[ed(json!({"start": 1}), "X")]).unwrap_err().contains("Invalid position"));
        assert!(apply_text_edits("ab", &[ed(json!({"start": {"line": 0, "character": 0}, "end": {"line": "x", "character": 0}}), "X")]).is_err());
    }

    #[test]
    fn content_changes_apply_in_sequence() {
        let c = |range: Option<Value>, text: &str| Change { range, text: text.into() };
        assert_eq!(apply_content_changes("hello", &[c(Some(r(0, 0, 0, 1)), "J"), c(None, "full"), c(Some(r(0, 4, 0, 4)), "!")]).unwrap(), "full!");
        assert_eq!(apply_content_changes("x", &[]).unwrap(), "x");
        assert!(apply_content_changes("x", &[c(Some(json!({})), "")]).is_err());
    }

    #[test]
    fn workspace_edit_uris_merge_and_ignore_resource_operations() {
        let e = json!({"range": r(0, 0, 0, 0), "newText": "x"});
        let edit = json!({"changes": {"file:///a": [e]}, "documentChanges": [
            {"textDocument": {"uri": "file:///a", "version": 1}, "edits": [e]},
            {"textDocument": {"uri": "file:///b"}, "edits": [e]},
            {"kind": "create", "uri": "file:///c"}]});
        assert_eq!(workspace_edit_uris(&edit), vec!["file:///a", "file:///b"]);
        assert!(workspace_edit_uris(&Value::Null).is_empty());
        assert_eq!(workspace_edit_uris(&json!({"documentChanges": [{"textDocument": {}}]})), vec![""]);
    }
}
