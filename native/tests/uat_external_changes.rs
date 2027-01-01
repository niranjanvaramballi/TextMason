//! Acceptance steps for files that another program changes while they are open. In a file of its own: the watcher of the
//! file service belongs to the process, and so to one window. The ids are those of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use uat::*;

/// UAT-F2, UAT-F3
#[gpui::test]
fn uat_changes_from_outside_reload_a_clean_file_and_spare_a_changed_one(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-external");
    a.services.start();
    let f = a.dir.join("ext.txt");
    write(&f, "v1");
    a.open_text(&f);
    a.watched(&f);
    write(&f, "v2 from outside");
    a.until("reloaded", |a| a.text() == "v2 from outside");
    a.keys("ctrl-home");
    a.type_("mine ");
    write(&f, "v3 outside");
    a.said("ext.txt changed on disk; your unsaved edits are kept");
    assert_eq!(a.text(), "mine v2 from outside");
    // saving asks before it goes over the other program's text
    a.keys("ctrl-s");
    a.answer("ext.txt changed on disk.", "Cancel");
    assert_eq!(read(&f), "v3 outside");
}
