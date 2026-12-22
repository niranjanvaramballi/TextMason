use super::*;
use crate::editor::Selection;
use serde_json::json;

fn at(line: u64, a: u64, b: u64) -> Value {
    json!({"start": {"line": line, "character": a}, "end": {"line": line, "character": b}})
}

fn model(text: &str, caret: usize) -> EditorModel {
    let mut m = EditorModel::new(text);
    m.set_caret(caret);
    m
}

fn labels(c: &Completion) -> Vec<&str> {
    c.shown.iter().map(|i| c.items[*i].label.as_str()).collect()
}

#[test]
fn language_ids() {
    for (p, id) in [("/w/a.TSX", "typescript"), ("C:\\w\\b.h", "cpp"), ("run.sh", "shell"), ("Dockerfile", "dockerfile"), ("x", "plaintext")] {
        assert_eq!(language_id(p), id, "{p}");
    }
}

#[test]
fn diagnostics_become_character_ranges() {
    let m = EditorModel::new("a😀bad\nx");
    let v = json!([
        {"range": at(0, 3, 6), "message": "wrong", "severity": 1, "source": "rustc", "code": "E1"},
        {"range": at(1, 0, 9), "message": "hm", "severity": 2, "code": 7},
        {"range": at(9, 0, 0), "message": "late", "severity": 4},
        {"message": "no range"}
    ]);
    let d = parse_diagnostics(&v, &m);
    assert_eq!(d.iter().map(|d| (d.range.clone(), d.severity, d.source.as_str())).collect::<Vec<_>>(), [(7..7, Severity::Hint, ""), (6..7, Severity::Warning, "7"), (2..5, Severity::Error, "rustc E1")]);
    assert!(parse_diagnostics(&Value::Null, &m).is_empty());
}

#[test]
fn hover_markdown_is_shown_as_text() {
    let md = "```rust\nfn a(b: &[u8]) -> *const T\n```\n\n---\n\n## Notes\nUse **this** `name` or [the `docs`](https://x.y/z) \\*here\\*.\n\n\nEnd";
    assert_eq!(hover_text(&json!({"kind": "markdown", "value": md})), "fn a(b: &[u8]) -> *const T\n\nNotes\nUse this name or the docs *here*.\n\nEnd");
    assert_eq!(hover_text(&json!({"kind": "plaintext", "value": "**kept** "})), "**kept**");
    assert_eq!(hover_text(&json!(["one", {"language": "c", "value": "int x"}, null])), "one\n\nint x");
    assert_eq!(hover_text(&Value::Null), "");
}

#[test]
fn locations_of_all_shapes() {
    let l = |line, col16| Location { path: "/w/a b.rs".into(), line, col16 };
    let uri = "file:///w/a%20b.rs";
    assert_eq!(parse_locations(&json!({"uri": uri, "range": at(3, 4, 5)}), "linux"), [l(3, 4)]);
    assert_eq!(parse_locations(&json!([{"targetUri": uri, "targetRange": at(1, 0, 9), "targetSelectionRange": at(2, 5, 6)}, {"targetUri": uri, "targetRange": at(1, 0, 9)}]), "linux"), [l(2, 5), l(1, 0)]);
    assert!(parse_locations(&json!([{"uri": "https://x", "range": at(0, 0, 0)}]), "linux").is_empty());
    assert!(parse_locations(&Value::Null, "linux").is_empty());
}

#[test]
fn completion_list_filters_while_typing() {
    let mut m = model("x.pr", 4);
    let answer = json!({"isIncomplete": true, "items": [
        {"label": "print", "sortText": "b", "kind": 3, "detail": "fn()\nmore"}, {"label": "private_field", "sortText": "a", "kind": 5}, {"label": "expr", "sortText": "0"}, {"label": "zzz"}, {"bad": 1}
    ]});
    let mut c = Completion::new(7, &answer, &m, 4).unwrap();
    assert!(c.incomplete);
    assert_eq!(labels(&c), ["print", "private_field", "expr"], "prefix matches first");
    assert_eq!((c.items[0].kind, c.items[0].detail.as_str()), ("function", "fn()"));
    m.type_text("i");
    m.type_text("v");
    assert!(c.refilter(&m));
    assert_eq!(labels(&c), ["private_field"]);
    c.step(1);
    assert_eq!(c.selected, 0);
    assert_eq!(c.insertion(&m).unwrap(), Insertion { before: 4, after: 0, text: "private_field".into(), select: 13..13 });
    m.type_text("(");
    assert!(!c.refilter(&m), "no longer in the word");
    m.set_selections(vec![Selection::caret(1)], 0);
    assert!(!c.refilter(&m));
    assert!(Completion::new(7, &json!([]), &m, 1).is_none());
    assert!(Completion::new(7, &Value::Null, &m, 1).is_none());
}

#[test]
fn an_empty_word_keeps_the_servers_order_and_choice() {
    let m = model("a.", 2);
    let c = Completion::new(1, &json!([{"label": "b", "sortText": "2"}, {"label": "a", "sortText": "3", "preselect": true}, {"label": "c", "sortText": "1"}]), &m, 2).unwrap();
    assert_eq!((labels(&c), c.selected), (vec!["c", "b", "a"], 2));
}

#[test]
fn edit_ranges_of_the_server_are_respected() {
    let mut m = model("foo.ba", 6);
    let item = json!([{"label": "bar", "textEdit": {"range": at(0, 3, 6), "newText": "?.bar"}, "filterText": ".bar"}]);
    let c = Completion::new(1, &item, &m, 6).unwrap();
    m.type_text("r");
    assert_eq!(c.insertion(&m).unwrap(), Insertion { before: 4, after: 0, text: "?.bar".into(), select: 5..5 });
    let m = model("    foo(x)", 6);
    let both = json!({"itemDefaults": {"editRange": {"insert": at(0, 4, 6), "replace": at(0, 4, 7)}, "insertTextFormat": 2}, "items": [{"label": "form", "textEditText": "for ${1:x} {\n\t$0\n}"}]});
    let c = Completion::new(1, &both, &m, 6).unwrap();
    assert_eq!(c.insertion(&m).unwrap(), Insertion { before: 2, after: 0, text: "for x {\n    \t\n    }".into(), select: 4..5 });
}

#[test]
fn snippets_expand() {
    let x = |s: &str| expand_snippet(s);
    assert_eq!(x("plain"), ("plain".into(), 5..5));
    assert_eq!(x("f($1, ${2:b})$0"), ("f(, b)".into(), 2..2));
    assert_eq!(x("${2:b} ${1:out ${3:in}}"), ("b out in".into(), 2..8));
    assert_eq!(x("a$0b"), ("ab".into(), 1..1));
    assert_eq!(x("${1|one,two|};"), ("one;".into(), 0..3));
    assert_eq!(x(r"\$5 \} $ {"), ("$5 } $ {".into(), 8..8));
    assert_eq!(x("${TM_FILENAME}x$NAME!"), ("x!".into(), 2..2));
    for broken in ["${1:a", "${", "$", "${1|a", "${1/x/y/", "\\"] {
        x(broken);
    }
}

#[test]
fn edits_sort_by_position() {
    let m = EditorModel::new("a\nb");
    let e = parse_edits(&[json!({"range": at(1, 0, 1), "newText": "B"}), json!({"range": at(0, 0, 0), "newText": "use x;\n"}), json!({})], &m);
    assert_eq!(e, [(0..0, "use x;\n".to_string()), (2..3, "B".to_string())]);
}
