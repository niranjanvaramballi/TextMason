use super::super::testkit::{setup, text, typed, wait_until};
use gpui::TestAppContext;
use serde_json::json;

#[gpui::test]
fn words_and_snippets_without_a_language_server(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-word-completion");
    typed(cx, &wb, "wonderful world\n");
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("wo");
    wait_until(cx, &wb, "list open", |w| w.lsp.completion.is_some());
    wb.read_with(cx, |w, _| {
        let c = w.lsp.completion.as_ref().unwrap();
        assert_eq!(c.shown.iter().map(|i| c.items[*i].label.as_str()).collect::<Vec<_>>(), ["world", "wonderful"], "the shorter one is closer");
    });
    cx.simulate_keystrokes("down up enter");
    assert_eq!(text(cx, &wb), "wonderful world\nworld");

    // Tab goes from stop to stop, and then it is Tab again
    wb.read_with(cx, |w, _| w.services.call_blocking("store:set", vec![json!("snippets"), json!({ "snippets": [{ "prefix": "wrap", "body": "<${1:tag}>$2</$1>$0", "description": "d" }] })]).unwrap());
    cx.simulate_input(" wrap");
    wait_until(cx, &wb, "snippet offered", |w| w.lsp.completion.as_ref().is_some_and(|c| c.chosen().is_some_and(|i| i.label == "wrap")));
    cx.simulate_keystrokes("tab");
    cx.simulate_input("b");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("x");
    assert_eq!(text(cx, &wb).lines().nth(1), Some("world <b>x</>"));
}
