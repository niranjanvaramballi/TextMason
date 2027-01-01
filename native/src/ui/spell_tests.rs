use super::super::testkit::{pick, setup, text, typed, wait_until};
use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn marked(cx: &mut VisualTestContext, wb: &Entity<Workbench>) -> Vec<String> {
    wb.read_with(cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        d.misspelled.iter().map(|r| d.model.slice(r.clone())).collect()
    })
}

#[gpui::test]
fn unknown_words_are_marked_corrected_and_learned(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-spelling");
    typed(cx, &wb, "The quikc brown fox. Zorblax quikc");
    wait_until(cx, &wb, "words marked", |w| w.state.doc().unwrap().doc.misspelled.len() == 3);
    wb.update(cx, |w, cx| {
        w.state.doc_mut().unwrap().doc.model.set_caret(6);
        w.spelling_suggestions(cx);
    });
    pick(cx, &wb, "“quick”");
    assert_eq!(text(cx, &wb), "The quick brown fox. Zorblax quikc");
    assert_eq!(marked(cx, &wb), ["Zorblax", "quikc"], "marks move with the text");
    wb.update(cx, |w, cx| {
        w.state.doc_mut().unwrap().doc.model.set_caret(23);
        w.add_word_at_caret(cx);
    });
    wait_until(cx, &wb, "word learned", |w| w.state.doc().unwrap().doc.misspelled.len() == 1);
    cx.simulate_keystrokes("ctrl-end");
    wb.update(cx, |w, cx| w.spelling_suggestions(cx));
    pick(cx, &wb, "Ignore");
    wait_until(cx, &wb, "word ignored", |w| w.state.doc().unwrap().doc.misspelled.is_empty());

    typed(cx, &wb, "wrnog");
    wait_until(cx, &wb, "marked again", |w| w.state.doc().unwrap().doc.misspelled.len() == 1);
    wb.update(cx, |w, cx| w.toggle_view_setting("spell.enabled", json!(false), json!(true), cx));
    wait_until(cx, &wb, "switched off", |w| w.state.docs.iter().all(|d| d.doc.misspelled.is_empty()));
}

#[test]
fn code_blocks_in_markdown_are_not_checked() {
    let mut d = Document::open("/a.md".into(), "A tetx `npmx` wrod\n\n```sh\nnpmx run\n```\n\nlast wrod\n", "utf8".into(), false, "LF");
    d.sync_syntax();
    let found: Vec<String> = words_in(&d, 0..7).into_iter().map(|w| w.0).collect();
    assert_eq!(found, ["tetx", "wrod", "last", "wrod"]);
}

#[test]
fn code_is_checked_in_comments_and_strings_only() {
    let mut d = Document::open("/a.rs".into(), "fn wrnog() {\n    // wrnog tetx\n    \"strng\";\n}\n", "utf8".into(), false, "LF");
    d.sync_syntax();
    let found: Vec<String> = words_in(&d, 0..5).into_iter().map(|w| w.0).collect();
    assert_eq!(found, ["wrnog", "tetx", "strng"]);
}
