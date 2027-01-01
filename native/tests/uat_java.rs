//! Acceptance steps for finding one's way in a Java project without a language server. The ids are those of
//! docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::{Modifiers, TestAppContext};
use uat::*;

/// UAT-J5a to UAT-J5d, SMOKE open folder + java index, SMOKE FR-L07 and FR-ED14
#[gpui::test]
fn uat_j5_ctrl_click_f12_and_back_in_a_java_project(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-j5");
    let fx = fixture(&a.dir);
    a.open_folder(&fx);
    a.wait("the project is indexed", |w, _| !w.ed.java.indexing && w.ed.java.files >= 5);
    a.open_text(&at(&fx, CONTROLLER));
    let ctrl = a.ctrl();
    let arrives = |a: &mut App, file: &str, line: usize| a.until(file, |a| a.title() == file && a.caret().0 == line);

    // a: a class name
    let p = a.word("OrderService service", 0, 1);
    a.click_at(p, ctrl);
    arrives(&mut a, "OrderService.java", 6);
    // b: a method, through the type of the field it is called on
    let p = a.word("save(o)", 0, 1);
    a.click_at(p, ctrl);
    arrives(&mut a, "OrderRepository.java", 6);
    // c: F12 on a static call, then back twice
    a.keys("alt-left");
    a.until("back in the service", |a| a.title() == "OrderService.java");
    a.click_word("log(", 1);
    a.keys("f12");
    arrives(&mut a, "Util.java", 4);
    a.keys("alt-left");
    a.until("back in the service again", |a| a.title() == "OrderService.java");
    a.keys("alt-left");
    a.until("back at the start", |a| a.title() == "OrderController.java");
    // d: a class of the JDK
    let p = a.word("String name", 0, 1);
    a.click_at(p, ctrl);
    a.said("No definition found");
    assert_eq!(a.title(), "OrderController.java");
    a.click_at(p, Modifiers::default());
    assert_eq!(a.caret().0, 9);
}
