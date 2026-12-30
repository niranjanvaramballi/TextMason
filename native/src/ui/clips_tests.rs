use super::super::testkit::{fill, pick, setup, text};
use super::*;
use gpui::TestAppContext;

#[gpui::test]
fn clips_are_added_inserted_and_filtered(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-clips");
    wb.update(cx, |w, cx| w.new_with("bold", None, cx));
    cx.simulate_keystrokes("ctrl-a ctrl-k l");
    wb.update(cx, |w, cx| {
        assert_eq!(w.state.side_view, crate::state::SideView::Clips);
        w.insert_clip("<b>$SEL$</b>$CARET$!", cx);
    });
    cx.simulate_input("?");
    assert_eq!(text(cx, &wb), "<b>bold</b>?!");
    cx.simulate_keystrokes("ctrl-z ctrl-z");
    assert_eq!(text(cx, &wb), "bold");

    cx.simulate_keystrokes("ctrl-a");
    wb.update(cx, |w, cx| w.add_clip(cx));
    pick(cx, &wb, "General");
    fill(cx, &wb, &[]);
    wb.read_with(cx, |w, _| assert!(all(&super::super::editing::load_store(&w.services, "clips")).contains(&("General".into(), "bold".into(), "bold".into()))));

    // the list shows what the filter finds; two clicks insert
    assert!(cx.debug_bounds("clip-Bold").is_some() && cx.debug_bounds("clip-Quote selection").is_some());
    let filter = wb.read_with(cx, |w, _| w.ed.clips.filter.clone());
    filter.update(cx, |f, cx| f.set_text("quote", cx));
    wb.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(cx.debug_bounds("clip-Bold").is_none() && cx.debug_bounds("clip-Quote selection").is_some());
}

#[gpui::test]
fn paste_from_history_offers_what_was_copied(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-clip-history");
    wb.update(cx, |w, cx| w.new_with("one two", None, cx));
    cx.simulate_keystrokes("ctrl-shift-right ctrl-c ctrl-end ctrl-shift-left ctrl-c");
    cx.write_to_clipboard(ClipboardItem::new_string("outside".into()));
    cx.simulate_keystrokes("ctrl-end ctrl-shift-v");
    cx.run_until_parked();
    wb.read_with(cx, |w, _| assert_eq!(w.ed.clips.history.iter().map(|t| t.trim()).collect::<Vec<_>>(), ["outside", "two", "one"]));
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(text(cx, &wb), "one twotwo");
}
