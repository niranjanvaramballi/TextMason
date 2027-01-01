//! Acceptance steps for files: saving, changes from outside, encodings, bytes, very large files and unsaved text. The
//! ids are those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use std::time::Instant;
use textmason_native::ui::hex_pane::HexPane;
use textmason_native::ui::large_view::LargeView;
use uat::*;

/// UAT-F1
#[gpui::test]
fn uat_saving_an_untitled_document_keeps_the_editor_working(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-save-untitled");
    let target = a.dir.join("saved-untitled.txt");
    a.new_doc("draft");
    a.keys("ctrl-s");
    a.choose_new(&target);
    a.wait("saved", |w, _| w.state.doc().is_some_and(|d| d.doc.path.is_some() && !d.doc.is_dirty()));
    assert_eq!(read(&target), "draft");
    a.keys("ctrl-end");
    a.type_("!");
    assert_eq!(a.text(), "draft!");
    assert!(a.read(|w, _| w.state.doc().unwrap().doc.is_dirty()));
    assert_eq!(read(&target), "draft", "typing alone writes nothing");
}

/// UAT-F4, SMOKE FR-E01 Windows-1252
#[gpui::test]
fn uat_a_file_is_read_again_in_another_encoding(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-encoding");
    let fx = fixture(&a.dir);
    a.open_text(&fx.join("latin.txt"));
    let now = |a: &mut App| a.read(|w, _| (w.state.doc().unwrap().doc.encoding.clone(), w.state.doc().unwrap().doc.lossless));
    assert_eq!(now(&mut a), ("windows1252".to_string(), true));
    assert!(a.text().starts_with("café crème"));
    let reopen = |a: &mut App, label: &str, id: &str| {
        a.palette("File: Reopen with Encoding…");
        a.cx.simulate_input(label);
        a.keys("enter");
        a.wait(id, |w, _| w.state.doc().is_some_and(|d| d.doc.encoding == id));
    };
    reopen(&mut a, "UTF-8", "utf8");
    assert!(!now(&mut a).1, "é is not valid UTF-8 in this file");
    reopen(&mut a, "1252", "windows1252");
    assert!(now(&mut a).1 && a.text().starts_with("café"));
}

/// SMOKE FR-E01/E02
#[gpui::test]
fn smoke_a_utf16_file_is_saved_byte_for_byte(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-utf16");
    let f = fixture(&a.dir).join("utf16.txt");
    let before = std::fs::read(&f).unwrap();
    a.open_text(&f);
    assert_eq!(a.read(|w, _| (w.state.doc().unwrap().doc.encoding.clone(), w.state.doc().unwrap().doc.eol)), ("utf16le".to_string(), "CRLF"));
    // a change and its opposite, so that the file is really written
    a.keys("ctrl-home");
    a.type_("x");
    a.save();
    assert_eq!(std::fs::read(&f).unwrap().len(), before.len() + 2);
    a.keys("backspace");
    a.save();
    assert_eq!(std::fs::read(&f).unwrap(), before);
}

/// SMOKE FR-E07
#[gpui::test]
fn smoke_a_character_the_encoding_does_not_have_blocks_the_save(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-unrepresentable");
    let f = fixture(&a.dir).join("latin.txt");
    let before = std::fs::read(&f).unwrap();
    a.open_text(&f);
    a.keys("ctrl-home");
    a.type_("✓");
    a.keys("ctrl-s");
    a.until("question", |a| a.cx.pending_prompt().is_some_and(|p| p.0.contains("Some characters in latin.txt cannot be saved") && p.1.contains('✓')));
    a.cx.simulate_prompt_answer("Cancel");
    a.cx.run_until_parked();
    assert_eq!(std::fs::read(&f).unwrap(), before);
    assert!(a.read(|w, _| w.state.doc().unwrap().doc.is_dirty()));
}

/// SMOKE FR-F16
#[gpui::test]
fn smoke_a_binary_file_opens_in_the_hex_view(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-binary");
    let f = fixture(&a.dir).join("data.bin");
    a.open(&f);
    let v = a.pane::<HexPane>("hex view");
    a.until("bytes shown", |a| a.cx.debug_bounds("hex-rows").is_some() && v.read_with(a.cx, |v, _| v.error.is_none() && v.path == f));
}

/// UAT-J1, SMOKE FR-B02
#[gpui::test]
fn uat_j1_a_log_of_40_mb_is_searched_and_the_hit_shown(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-j1");
    let f = a.dir.join("big.log");
    big_log(&f);
    let t = Instant::now();
    a.open(&f);
    let v = a.pane::<LargeView>("viewer");
    a.until("first page", |a| v.read_with(a.cx, |v, _| v.lines.get(&1).is_some_and(|l| l.contains("INFO"))));
    assert!(t.elapsed().as_secs() < 3, "the first page took {:?}", t.elapsed());
    a.until("lines counted", |a| v.read_with(a.cx, |v, _| v.indexed));

    a.click("large-find");
    a.cx.simulate_input("ERROR needle");
    a.keys("enter");
    a.wait("hit listed", |w, _| w.tools.results.title.starts_with("1 hit(s)"));
    // away from it, so that the click has something to do
    v.update(a.cx, |v, cx| v.reveal(1, cx));
    a.click("result-0");
    a.until("line shown", |a| v.read_with(a.cx, |v, _| v.current == NEEDLE_LINE && v.top <= NEEDLE_LINE && v.lines.get(&NEEDLE_LINE).is_some_and(|l| l.contains("ERROR needle"))));
    // 40 MB for every run add up; Windows may still hold the file
    let _ = std::fs::remove_file(&f);
}

/// SMOKE FR-F06, and the other half: a start after a crash brings the text back
#[gpui::test]
fn smoke_unsaved_text_is_journaled(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-hotexit");
    a.new_doc("unsaved text 123");
    a.until("journal", |a| a.services.call_blocking("hotexit:list", vec![]).unwrap().as_array().is_some_and(|l| l.iter().any(|j| j["text"] == "unsaved text 123")));
}

/// SMOKE REG-015
#[gpui::test]
fn smoke_a_file_closed_and_opened_again_can_be_edited(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-reopen");
    let f = fixture(&a.dir).join("README.md");
    a.open_text(&f);
    a.keys("ctrl-w");
    a.wait("closed", |w, _| w.state.docs.is_empty());
    a.open_text(&f);
    // the work that closing left behind has run
    a.cx.executor().advance_clock(std::time::Duration::from_secs(2));
    a.keys("ctrl-home");
    a.type_("still here ");
    assert!(a.text().starts_with("still here # TextMason"));
    a.save();
    assert!(read(&f).starts_with("still here # TextMason"));
}
