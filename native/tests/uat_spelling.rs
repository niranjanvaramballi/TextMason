//! Acceptance steps for the spell check. The ids are those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use serde_json::json;
use uat::*;

fn marked(a: &mut App) -> Vec<String> {
    a.read(|w, _| {
        let d = &w.state.doc().unwrap().doc;
        d.misspelled.iter().map(|r| d.model.slice(r.clone())).collect()
    })
}

fn language(a: &mut App, name: &str) {
    a.palette("Language: Change Language Mode…");
    a.choose(name);
}

/// UAT-SP1
#[gpui::test]
fn spelling_prose_and_comments_are_checked_and_names_in_code_are_not(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-spell-code");
    a.new_doc("");
    language(&mut a, "Markdown");
    a.type_("This sentense has a typo.\n");
    a.until("marked in prose", |a| marked(a) == ["sentense"]);
    a.new_doc("");
    language(&mut a, "JavaScript");
    a.type_("const recieveCount = 1; // we recieve data\nlet s = \"definately\";\n");
    a.until("marked in code", |a| marked(a) == ["recieve", "definately"]);
}

/// UAT-SP2
#[gpui::test]
fn spelling_suggestions_and_the_dictionary(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-spell-learn");
    a.new_doc("Flurbix is a sentense.\n");
    a.until("two words", |a| marked(a) == ["Flurbix", "sentense"]);
    a.keys("ctrl-home right right");
    a.palette("Spelling: Add Word at Cursor to Dictionary");
    a.until("learned", |a| marked(a) == ["sentense"]);
    a.click_word("sentense", 3);
    a.palette("Spelling: Suggestions…");
    a.choose("sentence");
    assert_eq!(a.text(), "Flurbix is a sentence.\n");
    a.until("nothing left", |a| marked(a).is_empty());
}

/// UAT-SP3, UAT-SP4
#[gpui::test]
fn spelling_marks_go_when_the_file_closes_or_the_check_is_switched_off(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-spell-off");
    a.new_doc("A sentense here.\n");
    a.until("marked", |a| marked(a) == ["sentense"]);
    a.keys("ctrl-w");
    a.answer("Do you want to save", "Don't Save");
    a.wait("the marks went with the document", |w, _| w.state.docs.is_empty());

    a.new_doc("Another sentense.\n");
    a.until("marked", |a| marked(a) == ["sentense"]);
    a.palette("View: Spell Check");
    a.until("no marks", |a| marked(a).is_empty());
    a.wait("saved", |w, _| tm_files::settings(w.services.host())["spell.enabled"] == json!(false));
    a.palette("View: Spell Check");
    a.until("marked again", |a| marked(a) == ["sentense"]);
}
