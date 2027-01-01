//! Language server answers beyond completion and problems: workspace edits, symbols, signature help, code actions and
//! hover text as Markdown. Reading them is plain Rust; [`crate::ui::lsp_actions`] asks the servers and shows them.
use crate::markdown::{self, Block};
use serde_json::{json, Value};
use std::ops::Range;

const SYMBOL_KINDS: [&str; 26] = [
    "File", "Module", "Namespace", "Package", "Class", "Method", "Property", "Field", "Constructor", "Enum", "Interface", "Function", "Variable", "Constant", "String", "Number", "Boolean", "Array", "Object", "Key",
    "Null", "EnumMember", "Struct", "Event", "Operator", "TypeParameter",
];

pub fn symbol_kind(v: &Value) -> &'static str {
    v.as_u64().and_then(|k| SYMBOL_KINDS.get((k as usize).checked_sub(1)?)).copied().unwrap_or("Symbol")
}

/// A `WorkspaceEdit` (`changes` and `documentChanges`) as the edits of each file, in the order the files appear.
pub fn workspace_edits(edit: &Value) -> Vec<(String, Vec<Value>)> {
    let mut out: Vec<(String, Vec<Value>)> = vec![];
    let changes = edit["changes"].as_object().into_iter().flatten().map(|(uri, e)| (uri.as_str(), e));
    let documents = edit["documentChanges"].as_array().into_iter().flatten().filter_map(|d| Some((d["textDocument"]["uri"].as_str()?, &d["edits"])));
    for (uri, edits) in changes.chain(documents) {
        let edits = edits.as_array().cloned().unwrap_or_default();
        match out.iter_mut().find(|(u, _)| u == uri) {
            Some((_, list)) => list.extend(edits),
            None => out.push((uri.to_string(), edits)),
        }
    }
    out
}

/// The edits as `tm_lsp::apply_text_edits` takes them.
pub fn text_edits(list: &[Value]) -> Vec<(Value, String)> {
    list.iter().filter(|e| e["range"].is_object()).map(|e| (e["range"].clone(), e["newText"].as_str().unwrap_or_default().to_string())).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: &'static str,
    pub detail: String,
    /// 0-based line and UTF-16 column of the name.
    pub line: usize,
    pub col16: usize,
    pub depth: usize,
}

/// `DocumentSymbol[]` (nested) or `SymbolInformation[]` (flat), in document order.
pub fn symbols(list: &Value) -> Vec<Symbol> {
    fn add(list: &Value, depth: usize, out: &mut Vec<Symbol>) {
        for s in list.as_array().into_iter().flatten() {
            let range = [&s["selectionRange"], &s["range"], &s["location"]["range"]].into_iter().find(|r| r.is_object());
            let (Some(name), Some(r)) = (s["name"].as_str(), range) else { continue };
            let detail = s["detail"].as_str().filter(|d| !d.is_empty()).or(s["containerName"].as_str()).unwrap_or_default();
            let at = |k: &str| r["start"][k].as_u64().unwrap_or(0) as usize;
            out.push(Symbol { name: name.into(), kind: symbol_kind(&s["kind"]), detail: detail.into(), line: at("line"), col16: at("character"), depth });
            if depth < 64 {
                add(&s["children"], depth + 1, out);
            }
        }
    }
    let mut out = vec![];
    add(list, 0, &mut out);
    out.sort_by_key(|s| (s.line, s.col16));
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    /// Bytes of `label` that are the parameter being typed.
    pub active: Option<Range<usize>>,
    pub docs: Vec<Block>,
    /// Which overload this is, of how many.
    pub index: usize,
    pub count: usize,
}

/// Signature `index` of an answer, or the one the server prefers.
pub fn signature(answer: &Value, index: Option<usize>) -> Option<Signature> {
    let list = answer["signatures"].as_array().filter(|l| !l.is_empty())?;
    let preferred = answer["activeSignature"].as_u64().unwrap_or(0) as usize;
    let index = index.unwrap_or(preferred).min(list.len() - 1);
    let s = &list[index];
    let label = s["label"].as_str()?.to_string();
    let param = s["activeParameter"].as_u64().or(answer["activeParameter"].as_u64()).unwrap_or(0) as usize;
    let p = &s["parameters"][param];
    let active = match &p["label"] {
        Value::String(t) => label.find(t.as_str()).map(|i| i..i + t.len()),
        Value::Array(a) => {
            let byte = |v: Option<&Value>| Some(byte_of_utf16(&label, v?.as_u64()? as usize));
            byte(a.first()).zip(byte(a.get(1))).map(|(x, y)| x..y.max(x))
        }
        _ => None,
    };
    let mut docs = markdown_blocks(&p["documentation"]);
    docs.extend(markdown_blocks(&s["documentation"]));
    Some(Signature { label, active: active.filter(|r| !r.is_empty()), docs, index, count: list.len() })
}

fn byte_of_utf16(s: &str, units: usize) -> usize {
    let mut left = units;
    for (i, c) in s.char_indices() {
        if left == 0 {
            return i;
        }
        left = left.saturating_sub(c.len_utf16());
    }
    s.len()
}

/// Hover contents or documentation: a string, `MarkupContent`, a marked string, or a list of them.
pub fn markdown_blocks(v: &Value) -> Vec<Block> {
    match v {
        Value::Array(a) => a.iter().flat_map(markdown_blocks).collect(),
        Value::String(s) => markdown::parse(s),
        Value::Object(o) => {
            let text = o.get("value").and_then(Value::as_str).unwrap_or_default();
            match (o.get("kind").and_then(Value::as_str), o.get("language").and_then(Value::as_str)) {
                _ if text.trim().is_empty() => vec![],
                (Some("markdown"), _) => markdown::parse(text),
                (Some(_), _) => vec![Block::Para(vec![markdown::Run { text: text.trim().into(), ..Default::default() }])],
                (None, lang) => vec![Block::Code { lang: lang.unwrap_or_default().into(), text: text.into() }],
            }
        }
        _ => vec![],
    }
}

/// `codeAction` answers that can be chosen: preferred ones first, disabled ones left out.
pub fn code_actions(answer: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = answer.as_array().into_iter().flatten().filter(|a| a["title"].is_string() && a["disabled"].is_null()).cloned().collect();
    out.sort_by_key(|a| a["isPreferred"] != true);
    out
}

/// Do two LSP ranges overlap or touch?
pub fn ranges_touch(a: &Value, b: &Value) -> bool {
    let at = |v: &Value| (v["line"].as_u64().unwrap_or(0), v["character"].as_u64().unwrap_or(0));
    at(&a["start"]) <= at(&b["end"]) && at(&b["start"]) <= at(&a["end"])
}

/// The question `workspace/executeCommand` for a Command; one without arguments must not say null.
pub fn command_params(command: &Value) -> Value {
    let mut p = json!({ "command": command["command"] });
    if command["arguments"].is_array() {
        p["arguments"] = command["arguments"].clone();
    }
    p
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_command_without_arguments_leaves_them_out() {
        assert_eq!(command_params(&json!({ "title": "x", "command": "a" })), json!({ "command": "a" }));
        assert_eq!(command_params(&json!({ "command": "a", "arguments": null })), json!({ "command": "a" }));
        assert_eq!(command_params(&json!({ "command": "a", "arguments": [1] })), json!({ "command": "a", "arguments": [1] }));
    }

    use super::*;
    use serde_json::json;

    fn at(l: u64, a: u64, b: u64) -> Value {
        json!({ "start": { "line": l, "character": a }, "end": { "line": l, "character": b } })
    }

    #[test]
    fn workspace_edits_of_both_shapes_are_grouped_by_file() {
        let e = |t: &str| json!({ "range": at(0, 0, 1), "newText": t });
        let edit = json!({ "changes": { "file:///a": [e("1")] }, "documentChanges": [{ "textDocument": { "uri": "file:///b" }, "edits": [e("2")] }, { "kind": "create", "uri": "file:///c" }, { "textDocument": { "uri": "file:///a" }, "edits": [e("3")] }] });
        let got = workspace_edits(&edit);
        assert_eq!(got.iter().map(|(u, e)| (u.as_str(), e.len())).collect::<Vec<_>>(), [("file:///a", 2), ("file:///b", 1)]);
        assert_eq!(text_edits(&got[0].1)[1], (at(0, 0, 1), "3".to_string()));
        assert!(workspace_edits(&Value::Null).is_empty());
    }

    #[test]
    fn symbols_nested_and_flat() {
        let nested = json!([{ "name": "B", "kind": 5, "range": at(4, 0, 9), "selectionRange": at(4, 6, 7), "children": [{ "name": "f", "kind": 6, "detail": "()", "range": at(5, 2, 9), "selectionRange": at(5, 2, 3) }] }, { "name": "a", "kind": 99, "range": at(1, 0, 1) }, { "kind": 1 }]);
        let got = symbols(&nested);
        assert_eq!(got.iter().map(|s| (s.name.as_str(), s.kind, s.line, s.col16, s.depth)).collect::<Vec<_>>(), [("a", "Symbol", 1, 0, 0), ("B", "Class", 4, 6, 0), ("f", "Method", 5, 2, 1)]);
        let flat = symbols(&json!([{ "name": "x", "kind": 13, "containerName": "m", "location": { "uri": "u", "range": at(2, 1, 2) } }]));
        assert_eq!((flat[0].detail.as_str(), flat[0].line), ("m", 2));
        assert!(symbols(&Value::Null).is_empty());
    }

    #[test]
    fn signature_parameters_by_text_and_by_offset() {
        let a = json!({ "activeSignature": 1, "activeParameter": 1, "signatures": [{ "label": "f()" }, { "label": "f(a: 😀, b)", "documentation": "Adds", "parameters": [{ "label": "a: 😀" }, { "label": [9, 10], "documentation": { "kind": "markdown", "value": "**b**" } }] }] });
        let s = signature(&a, None).unwrap();
        assert_eq!((&s.label[s.active.clone().unwrap()], s.index, s.count, s.docs.len()), ("b", 1, 2, 2));
        assert_eq!(signature(&a, Some(0)).unwrap().active, None);
        assert_eq!(signature(&a, Some(9)).unwrap().index, 1);
        assert!(signature(&json!({ "signatures": [] }), None).is_none() && signature(&Value::Null, None).is_none());
    }

    #[test]
    fn documentation_of_all_shapes() {
        let plain = |v: Value| markdown::plain(&markdown_blocks(&v));
        assert_eq!(plain(json!("**a**")), "a");
        assert_eq!(plain(json!({ "kind": "plaintext", "value": "**a** " })), "**a**");
        assert_eq!(plain(json!(["x", { "language": "c", "value": "int y" }, null])), "x\n\nint y");
        assert!(markdown_blocks(&json!({ "kind": "markdown", "value": "  " })).is_empty());
    }

    #[test]
    fn actions_and_touching_ranges() {
        let a = code_actions(&json!([{ "title": "one" }, { "title": "off", "disabled": { "reason": "no" } }, { "title": "best", "isPreferred": true }, {}]));
        assert_eq!(a.iter().map(|a| a["title"].as_str().unwrap()).collect::<Vec<_>>(), ["best", "one"]);
        assert!(ranges_touch(&at(1, 0, 3), &at(1, 3, 5)) && !ranges_touch(&at(1, 0, 3), &at(1, 4, 5)) && !ranges_touch(&at(1, 0, 3), &at(2, 0, 1)));
    }
}
