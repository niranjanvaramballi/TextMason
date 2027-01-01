//! Acceptance steps for comparing and merging (requirements AT-016 to AT-035, FR-DIFF, FR-MRG). The ids are those of
//! docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::{Entity, TestAppContext};
use serde_json::json;
use std::path::{Path, PathBuf};
use textmason_native::ui::changes_pane::{BinaryPane, ChangesPane};
use textmason_native::ui::diff_pane::DiffPane;
use textmason_native::ui::merge_pane::MergePane;
use uat::*;

fn files(dir: &Path) -> PathBuf {
    let v2 = dir.join("v2");
    for (f, t) in [
        ("L/a.txt", &b"alpha\nbeta\ngamma\n"[..]),
        ("R/a.txt", b"alpha\nBETA\ngamma\ndelta\n"),
        ("L/same.txt", b"x"),
        ("R/same.txt", b"x"),
        ("L/onlyL.txt", b"l"),
        ("R/sub/onlyR.txt", b"r"),
        ("L/b.bin", &[0, 1, 2]),
        ("R/b.bin", &[0, 9, 2, 3]),
        ("base.txt", b"l1\nl2\nl3\nl4\nl5\n"),
        ("left.txt", b"l1\nLEFT\nl3\nl4\nl5\nadded\n"),
        ("right.txt", b"l1\nRIGHT\nl3\nl4r\nl5\n"),
    ] {
        write(&at(&v2, f), t);
    }
    v2
}

/// Ctrl+K C, and both files from the system's dialog.
fn compare(a: &mut App, left: &Path, right: &Path) -> Entity<DiffPane> {
    a.keys("ctrl-k c");
    for p in [left, right] {
        a.choose("Browse for a file…");
        a.choose_paths(&[p]);
    }
    a.pane::<DiffPane>("comparison")
}

/// AT-016, AT-017, AT-018, AT-023
#[gpui::test]
fn at_016_to_018_and_023_differences_are_counted_and_stepped_through(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-at016");
    let v2 = files(&a.dir);
    let d = compare(&mut a, &at(&v2, "L/same.txt"), &at(&v2, "R/same.txt"));
    assert_eq!(d.read_with(a.cx, |d, _| d.differences()), 0);
    a.close_all();

    let d = compare(&mut a, &at(&v2, "L/a.txt"), &at(&v2, "R/a.txt"));
    d.read_with(a.cx, |d, _| assert_eq!((d.differences(), d.stats.added, d.stats.modified), (2, 1, 1)));
    let at = |a: &mut App| d.read_with(a.cx, |d, _| d.current);
    assert_eq!(at(&mut a), Some(0));
    a.keys("f7");
    assert_eq!(at(&mut a), Some(1));
    a.palette("Compare: Previous Difference");
    assert_eq!(at(&mut a), Some(0));
}

/// AT-019, AT-020, AT-021, AT-022
#[gpui::test]
fn at_019_to_022_word_and_character_level_and_what_is_ignored(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-at019");
    let v2 = files(&a.dir);
    write(&v2.join("w1.txt"), "one  two\nthree\n");
    write(&v2.join("w2.txt"), "one two\nthree\n");
    let d = compare(&mut a, &at(&v2, "L/a.txt"), &at(&v2, "R/a.txt"));
    a.click("diff-case");
    assert_eq!(d.read_with(a.cx, |d, _| d.differences()), 1, "beta and BETA are the same");
    a.click("diff-case");
    assert_eq!(d.read_with(a.cx, |d, _| d.differences()), 2);
    // the report draws the same marks as the view: whole words, or single characters
    write(&v2.join("c1.txt"), "colour\n");
    write(&v2.join("c2.txt"), "color\n");
    let words = compare(&mut a, &v2.join("c1.txt"), &v2.join("c2.txt"));
    assert!(words.read_with(a.cx, |d, _| !d.prefs.chars && d.report().contains("<del>colour</del>")));
    a.click("diff-chars");
    assert!(words.read_with(a.cx, |d, _| d.prefs.chars && d.report().contains("<del>u</del>")));
    a.wait("kept as a setting", |w, _| tm_files::settings(w.services.host())["diff.granularity"] == "char");
    let d = compare(&mut a, &v2.join("w1.txt"), &v2.join("w2.txt"));
    assert_eq!(d.read_with(a.cx, |d, _| d.differences()), 1);
    a.click("diff-ws");
    assert_eq!(d.read_with(a.cx, |d, _| d.differences()), 0);
}

/// AT-024, AT-025: both sides are one list of rows, so they scroll together; the comparison follows the documents
#[gpui::test]
fn at_024_025_the_comparison_follows_an_edit(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-at024");
    a.new_doc("a\nb\nc");
    let (left, _) = (a.title(), a.new_doc("a\nb\nc"));
    let right = a.title();
    a.keys("ctrl-k c");
    a.choose(&left);
    a.choose(&right);
    let d = a.pane::<DiffPane>("comparison");
    assert_eq!(d.read_with(a.cx, |d, _| d.differences()), 0);
    a.click(&format!("tab-0-{right}"));
    a.keys("ctrl-home down shift-end");
    a.type_("X");
    a.click(&format!("pane-tab-{left} ↔ {right}"));
    a.until("refreshed", |a| d.read_with(a.cx, |d, _| d.differences() == 1));
}

/// AT-026, FR-DIFF-026
#[gpui::test]
fn at_026_folders_and_bytes_are_compared(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-at026");
    let v2 = files(&a.dir);
    a.palette("Compare: Compare Folders…");
    a.choose_paths(&[&v2.join("L")]);
    a.choose_paths(&[&v2.join("R")]);
    let c = a.pane::<ChangesPane>("folder comparison");
    c.read_with(a.cx, |c, _| assert_eq!(c.subtitle, "2 modified · 1 only left · 1 only right · 1 identical"));

    a.palette("Compare: Compare Binary Files…");
    a.choose_paths(&[&at(&v2, "L/b.bin")]);
    a.choose_paths(&[&at(&v2, "R/b.bin")]);
    let b = a.pane::<BinaryPane>("byte comparison");
    b.read_with(a.cx, |b, _| {
        assert_eq!(b.diffs, [(1, 1, 9)]);
        assert_eq!(b.summary, "1 differing byte(s) in the common range; sizes differ by 1 B.");
    });
}

fn merge(a: &mut App, v2: &Path) -> Entity<MergePane> {
    a.palette("Merge: Merge Three Files (with Base)…");
    for f in ["base.txt", "left.txt", "right.txt"] {
        a.choose("Browse for a file…");
        a.choose_paths(&[&v2.join(f)]);
    }
    a.pane::<MergePane>("merge")
}

/// AT-027, AT-028, AT-029, AT-030, AT-032, AT-033, AT-035
#[gpui::test]
fn at_027_to_035_a_three_way_merge_is_saved_once_its_conflict_is_decided(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-at027");
    let v2 = files(&a.dir);
    let out = v2.join("merged.txt");
    let m = merge(&mut a, &v2);
    m.read_with(a.cx, |m, _| assert_eq!((m.session.unresolved(), m.session.summary().auto_merged, m.session.cannot_save().is_some()), (1, 2, true)));
    a.palette("Merge: Save Result");
    a.said("The merge cannot be saved yet");
    assert!(!out.exists());
    a.palette("Merge: Accept Left");
    assert!(m.read_with(a.cx, |m, _| m.session.result("\n")).contains("LEFT"));
    a.palette("Merge: Undo Decision");
    assert_eq!(m.read_with(a.cx, |m, _| m.session.unresolved()), 1);
    a.palette("Merge: Accept Right");
    a.palette("Merge: Save Result");
    a.choose_new(&out);
    a.said("Merged result saved to merged.txt.");
    assert_eq!(read(&out), "l1\nRIGHT\nl3\nl4r\nl5\nadded\n");
}

/// AT-031, AT-034
#[gpui::test]
fn at_031_034_text_written_by_hand_is_kept_and_undone(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-at031");
    let v2 = a.dir.join("v2");
    for (f, t) in [("base.txt", "a\nb\nc"), ("left.txt", "a\nX\nc"), ("right.txt", "a\nY\nc")] {
        write(&v2.join(f), t);
    }
    let m = merge(&mut a, &v2);
    let now = |a: &mut App| m.read_with(a.cx, |m, _| (m.session.result("\n"), m.session.unresolved()));
    a.palette("Merge: Edit Block…");
    // the box holds the conflict with its markers; all of it is replaced
    a.wait("dialog", |w, cx| w.features.dialog.read(cx).form().is_some_and(|f| f.title == "Edit merged block"));
    let all = if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" };
    a.keys(all);
    a.cx.simulate_input("hand");
    a.keys("enter");
    assert_eq!(now(&mut a), ("a\nhand\nc".to_string(), 0));
    a.palette("Merge: Accept Left");
    assert_eq!(now(&mut a).0, "a\nX\nc");
    a.palette("Merge: Undo Decision");
    assert_eq!(now(&mut a).0, "a\nhand\nc");
    a.palette("Merge: Undo Decision");
    assert_eq!(now(&mut a).1, 1);
}

/// FR-MRG-022
#[gpui::test]
fn fr_mrg_022_conflict_markers_open_in_the_merge_view_or_are_removed(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-mrg022");
    let f = a.dir.join("c.txt");
    write(&f, "x\n<<<<<<< ours\nA\n=======\nB\n>>>>>>> theirs\ny\n");
    a.open_text(&f);
    a.palette("Merge: Resolve Conflict Markers in Merge View");
    let m = a.pane::<MergePane>("merge");
    assert_eq!(m.read_with(a.cx, |m, _| m.session.unresolved()), 1);
    a.keys("ctrl-w");
    a.wait("closed", |w, _| w.pane_in_front().is_none());
    a.palette("Merge: Remove Conflict Markers…");
    a.choose("Keep ours");
    assert_eq!(a.text(), "x\nA\ny\n");
}

/// SMOKE FR-C01/C02
#[gpui::test]
fn smoke_a_changed_document_is_compared_with_the_saved_file(cx: &mut TestAppContext) {
    let mut a = start_with(cx, "uat-compare-saved", json!({}));
    let f = fixture(&a.dir).join("README.md");
    a.open_text(&f);
    a.keys("ctrl-a");
    a.type_("# Changed\n");
    a.palette("Compare: Compare with Saved");
    let d = a.pane::<DiffPane>("comparison");
    assert!(d.read_with(a.cx, |d, _| d.differences()) > 0);
    a.keys("ctrl-w");
    a.wait("the document again", |w, _| w.pane_in_front().is_none());
    a.palette("Edit: Undo to Last Save");
    assert!(a.text().contains("Some **bold** text."));
}
