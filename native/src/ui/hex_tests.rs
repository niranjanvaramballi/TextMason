use super::super::feature_kit::{rig, Mocks, Rig};
use super::*;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

fn open<'a>(cx: &'a mut TestAppContext, name: &str, bytes: &[u8]) -> (Rig, &'a mut VisualTestContext, PathBuf, Entity<HexPane>) {
    let (r, cx) = rig(cx, name, json!({ "lsp.enabled": false }), Mocks::new());
    let f = r.dir.join("a.bin");
    std::fs::write(&f, bytes).unwrap();
    let p = f.clone();
    r.wb.update(cx, |w, cx| w.open_path(p, cx));
    r.wait(cx, "hex view", |w, cx| w.front::<HexPane>().is_some_and(|v| v.read(cx).byte(0).is_some()));
    let v = r.read(cx, |w, _| w.front::<HexPane>().unwrap());
    (r, cx, f, v)
}

#[test]
fn columns_offsets_and_pasted_digits() {
    assert_eq!((hex_col(0), hex_col(7), hex_col(8), TEXT_COL), (10, 31, 35, 60));
    assert_eq!((byte_at(0.), byte_at(10.), byte_at(13.4), byte_at(35.), byte_at(56.)), ((0, false), (0, false), (1, false), (8, false), (15, false)));
    assert_eq!((byte_at(60.), byte_at(75.5), byte_at(500.)), ((0, true), (15, true), (15, true)));
    assert_eq!((parse_offset(" 0x1F "), parse_offset("1f"), parse_offset("31"), parse_offset("zz"), parse_offset("")), (Some(31), Some(31), Some(31), None, None));
    assert_eq!(parse_hex("DE AD\nbe,ef"), Some(vec![0xde, 0xad, 0xbe, 0xef]));
    assert_eq!(parse_hex("0xDE, 0xAD"), Some(vec![0xde, 0xad]));
    assert_eq!((parse_hex("abc"), parse_hex("hello"), parse_hex("")), (None, None, None));
}

#[gpui::test]
fn a_binary_file_is_changed_byte_by_byte_and_saved(cx: &mut TestAppContext) {
    let bytes: Vec<u8> = (0..=255u8).cycle().take(1000).collect();
    let (r, cx, f, v) = open(cx, "native-hex", &bytes);
    r.read(cx, |w, _| assert!(w.state.docs.iter().all(|d| d.doc.path.is_none()), "no text tab for it"));

    // digits: two for a byte, then the next one
    cx.simulate_keystrokes("down right");
    cx.simulate_input("fFz0");
    r.read(cx, |_, cx| {
        let v = v.read(cx);
        assert_eq!((v.cursor, v.low), (18, true));
        assert_eq!(v.edits, BTreeMap::from([(17, 0xff), (18, 0x02)]));
    });
    cx.simulate_keystrokes("ctrl-z");
    r.read(cx, |_, cx| assert_eq!(v.read(cx).edits, BTreeMap::from([(17, 0xff)])));
    cx.simulate_keystrokes("ctrl-z ctrl-z");
    r.read(cx, |_, cx| assert!(v.read(cx).edits.is_empty()));
    cx.simulate_keystrokes("ctrl-y ctrl-y");
    r.read(cx, |_, cx| assert_eq!(v.read(cx).edits, BTreeMap::from([(17, 0xff)])));

    // text on the right side, at the end of the file: it does not grow
    cx.simulate_keystrokes("ctrl-end tab left");
    cx.simulate_input("Hello");
    r.read(cx, |_, cx| assert_eq!(v.read(cx).edits, BTreeMap::from([(17, 0xff), (998, b'H'), (999, b'e')])));
    assert_eq!(std::fs::read(&f).unwrap(), bytes, "nothing is written before Save");
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "saved", |_, cx| v.read(cx).edits.is_empty());
    let mut want = bytes.clone();
    want[17] = 0xff;
    want[998..].copy_from_slice(b"He");
    assert_eq!(std::fs::read(&f).unwrap(), want);
    r.wait(cx, "saved bytes shown", |_, cx| v.read(cx).byte(17) == Some(0xff));

    // copy as digits and as text
    cx.simulate_keystrokes("left shift-right ctrl-c");
    r.wait(cx, "text copied", |_, cx| cx.read_from_clipboard().and_then(|c| c.text()).as_deref() == Some("He"));
    cx.simulate_keystrokes("tab ctrl-c");
    r.wait(cx, "digits copied", |_, cx| cx.read_from_clipboard().and_then(|c| c.text()).as_deref() == Some("48 65"));

    // a click puts the cursor on a byte
    let at = r.read(cx, |_, cx| {
        let v = v.read(cx);
        v.body.origin + point(px(LEFT) + v.char_width * (hex_col(3) as f32 + 0.5), px(ROW * 1.5))
    });
    let top = r.read(cx, |_, cx| v.read(cx).top);
    cx.simulate_click(at, Modifiers::default());
    r.read(cx, |_, cx| assert_eq!(v.read(cx).cursor, (top + 1) * 16 + 3));
}

#[gpui::test]
fn changes_are_not_lost_by_accident(cx: &mut TestAppContext) {
    let (r, cx, f, v) = open(cx, "native-hex-guard", &[0; 64]);
    cx.simulate_input("aa");
    // another program changes the file: nothing of it is overwritten
    std::fs::write(&f, [9, 9, 9, 9, 9]).unwrap();
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "refused", |w, _| w.state.status.as_ref().is_some_and(|s| s.1 && s.0.contains("changed on disk")));
    assert_eq!(std::fs::read(&f).unwrap(), [9; 5]);
    // closing the tab or the window asks
    cx.simulate_keystrokes("ctrl-w");
    r.dialog(cx, "Close the hex view without saving?", &[], false);
    r.read(cx, |w, _| assert!(w.front::<HexPane>().is_some()));
    let stays = cx.update(|window, cx| r.wb.update(cx, |w, cx| !w.may_close(window, cx)));
    assert!(stays);
    r.dialog(cx, "Close the window without saving?", &[], false);
    // Reload shows the new bytes
    r.click(cx, "hex-reload");
    r.dialog(cx, "Discard the changes to a.bin?", &[], true);
    r.wait(cx, "read again", |_, cx| v.read(cx).edits.is_empty() && v.read(cx).byte(4) == Some(9));
}

#[gpui::test]
fn between_text_and_bytes(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-hex-toggle", json!({ "lsp.enabled": false }), Mocks::new());
    let f = r.dir.join("a.txt");
    std::fs::write(&f, "hi\n").unwrap();
    let p = f.clone();
    cx.simulate_keystrokes("ctrl-k h");
    assert_eq!(r.status(cx), "Hex view needs a file on disk.");
    r.wb.update(cx, |w, cx| w.open_path(p, cx));
    r.wait(cx, "file open", |w, _| w.state.doc().is_some_and(|d| d.doc.path.is_some()));
    cx.simulate_keystrokes("ctrl-k h");
    r.wait(cx, "bytes", |w, cx| w.front::<HexPane>().is_some_and(|v| v.read(cx).byte(1) == Some(b'i')));
    // saved bytes show up in the open document
    cx.simulate_input("4A");
    cx.simulate_keystrokes("ctrl-s");
    r.wait(cx, "document follows", |w, _| w.state.docs.iter().any(|d| d.doc.model.text() == "Ji\n"));
    cx.simulate_keystrokes("ctrl-k h");
    r.wait(cx, "text again", |w, _| w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.model.text() == "Ji\n"));

    // a binary file as text, on request
    let b = r.dir.join("b.bin");
    std::fs::write(&b, [0u8, 0, 65, 66, 0]).unwrap();
    r.wb.update(cx, |w, cx| w.open_path(b, cx));
    r.wait(cx, "hex view", |w, _| w.front::<HexPane>().is_some());
    r.click(cx, "hex-as-text");
    r.wait(cx, "as text", |w, _| w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.model.text().contains("AB")));
}
