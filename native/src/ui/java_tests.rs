use super::super::testkit::{caret, fill, open, pick, setup, setup_with, status, text, wait_until};
use super::*;
use gpui::{point, Entity, Modifiers, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};

const FILES: [(&str, &str); 5] = [
    ("model/Order.java", "package com.acme.model;\n\npublic class Order {\n    public Order(String name) { }\n}\n"),
    ("web/OrderController.java", "package com.acme.web;\n\nimport com.acme.order.OrderService;\nimport com.acme.model.Order;\n\npublic class OrderController {\n    private final OrderService service = new OrderService(null);\n\n    public Order create(String name) {\n        return service.place(name);\n    }\n}\n"),
    ("util/Util.java", "package com.acme.util;\n\npublic final class Util {\n    public static void log(String s) { System.out.println(s); }\n}\n"),
    ("order/OrderRepository.java", "package com.acme.order;\n\nimport com.acme.model.Order;\n\npublic interface OrderRepository {\n    void save(Order order);\n}\n"),
    ("order/OrderService.java", "package com.acme.order;\n\nimport com.acme.model.Order;\nimport com.acme.util.Util;\n\npublic class OrderService {\n    private final OrderRepository repo;\n\n    public Order place(String name) {\n        Order o = new Order(name);\n        Util.log(\"placing\");\n        repo.save(o);\n        return o;\n    }\n}\n"),
];

fn write(root: &Path, file: &str, text: &str) -> PathBuf {
    let p = file.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

fn project(cx: &mut VisualTestContext, wb: &Entity<Workbench>, dir: &Path) -> PathBuf {
    let root = dir.join("ws");
    FILES.iter().for_each(|(f, t)| drop(write(&root, f, t)));
    let r = root.clone();
    wb.update(cx, |w, cx| w.open_folder(r, cx));
    wait_until(cx, wb, "indexed", |w| !w.ed.java.indexing && w.ed.java.files == 5);
    root
}

/// The middle of the first character of `what`.
fn spot(cx: &mut VisualTestContext, wb: &Entity<Workbench>, what: &str) -> gpui::Point<gpui::Pixels> {
    cx.run_until_parked();
    wb.read_with(cx, |w, _| {
        let m = &w.state.doc().unwrap().doc.model;
        let (l, c) = m.line_col(m.text().find(what).unwrap_or_else(|| panic!("{what}")));
        let layout = w.layout.as_ref().unwrap();
        layout.caret_bounds(l, c).unwrap().center() + point(layout.char_width * 0.3, gpui::px(0.))
    })
}

fn ctrl_click(cx: &mut VisualTestContext, wb: &Entity<Workbench>, what: &str) {
    let at = spot(cx, wb, what);
    let ctrl = cx.update(|_, cx| Modifiers::secondary_key(cx));
    cx.simulate_click(at, ctrl);
}

#[track_caller]
fn arrives(cx: &mut VisualTestContext, wb: &Entity<Workbench>, file: &str, line: usize) {
    wait_until(cx, wb, file, |w| w.state.doc().is_some_and(|d| d.doc.title() == file));
    assert_eq!(caret(cx, wb).0 + 1, line, "{file}");
}

#[test]
fn what_stands_before_the_dot() {
    assert_eq!(["  this . repo.", "Util.", "a.b.C .", "x = ", "f()."].map(qualifier), [Some("this.repo".into()), Some("Util".into()), Some("a.b.C".into()), None, None]);
}

#[gpui::test]
fn classes_methods_and_static_calls_are_found(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-java-nav");
    let root = project(cx, &wb, &dir);
    open(cx, &wb, &root.join("web").join("OrderController.java"));
    ctrl_click(cx, &wb, "OrderService service");
    arrives(cx, &wb, "OrderService.java", 6);
    ctrl_click(cx, &wb, "save(o)");
    arrives(cx, &wb, "OrderRepository.java", 6);
    cx.simulate_keystrokes("alt-left");
    arrives(cx, &wb, "OrderService.java", 12);
    let log = spot(cx, &wb, "log(");
    cx.simulate_click(log, Modifiers::default());
    cx.simulate_keystrokes("f12");
    arrives(cx, &wb, "Util.java", 4);
    cx.simulate_keystrokes("alt-left alt-left");
    wait_until(cx, &wb, "back at the start", |w| w.state.doc().unwrap().doc.title() == "OrderController.java");
    // a class of the JDK is nowhere in the folder
    ctrl_click(cx, &wb, "String name");
    wait_until(cx, &wb, "said so", |w| w.state.status.as_ref().is_some_and(|s| s == &("No definition found".to_string(), false)));
    arrives(cx, &wb, "OrderController.java", 9);
}

#[gpui::test]
fn peeking_into_a_class_and_text_that_is_not_saved(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-java-peek");
    let root = project(cx, &wb, &dir);
    open(cx, &wb, &root.join("order").join("OrderRepository.java"));
    // two new lines above the method that the file on disk does not have
    cx.simulate_keystrokes("ctrl-home end enter enter");
    let before = text(cx, &wb);
    open(cx, &wb, &root.join("order").join("OrderService.java"));
    wait_until(cx, &wb, "told to the index", |w| w.ed.java.push.is_none());
    let save = spot(cx, &wb, "save(o)");
    cx.simulate_click(save, Modifiers::default());
    cx.simulate_keystrokes("alt-f12");
    wait_until(cx, &wb, "panel", |w| w.lsp.peek.as_ref().is_some_and(|p| p.targets.len() == 1 && p.targets[0].line == 7));
    cx.run_until_parked();
    assert!(cx.debug_bounds("peek-line-7").is_some());
    cx.simulate_keystrokes("enter");
    arrives(cx, &wb, "OrderRepository.java", 8);
    assert_eq!(text(cx, &wb), before);
}

#[gpui::test]
fn rebuilding_and_going_to_a_class(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup(cx, "native-java-rebuild");
    let run = |cx: &mut VisualTestContext, title: &'static str| cx.update(|window, cx| wb.update(cx, |w, cx| assert!(super::super::actions::run(title, w, window, cx))));
    run(cx, "Java: Rebuild Java Index");
    assert_eq!(status(cx, &wb), "Open a folder containing Java sources first.");
    let root = project(cx, &wb, &dir);
    wb.read_with(cx, |w, _| assert_eq!(w.java_status().as_deref(), Some("Java: 5 files")));
    // written by another program: not known until the index is built again
    let more = write(&root, "extra/Order.java", "package com.acme.extra;\npublic class Order {}\n");
    write(&root, "extra/Fresh.java", "package com.acme.extra;\n\n\npublic class Fresh {}\n");
    run(cx, "Java: Go to Java Class…");
    fill(cx, &wb, &[("value", "Fresh")]);
    wait_until(cx, &wb, "unknown", |w| w.state.status.as_ref().is_some_and(|s| s.0.contains("No class")));
    run(cx, "Java: Rebuild Java Index");
    wait_until(cx, &wb, "ready", |w| w.state.status.as_ref().is_some_and(|s| s.0.starts_with("Java index ready: 7 file(s) in ")));
    run(cx, "Java: Go to Java Class…");
    fill(cx, &wb, &[("value", "com.acme.extra.Fresh")]);
    arrives(cx, &wb, "Fresh.java", 4);
    run(cx, "Java: Go to Java Class…");
    fill(cx, &wb, &[("value", "Order")]);
    pick(cx, &wb, "com.acme.extra");
    wait_until(cx, &wb, "the chosen one", |w| w.state.doc().unwrap().doc.path.as_deref() == Some(&*more));

    // the item in the status bar goes with the folder
    wb.update(cx, |w, cx| w.close_folder(cx));
    wait_until(cx, &wb, "gone", |w| w.java_status().is_none());
}

#[gpui::test]
fn the_setting_turns_it_off(cx: &mut TestAppContext) {
    let (wb, cx, dir) = setup_with(cx, "native-java-off", r#"{"lsp.enabled": false, "java.navigation.enabled": false}"#);
    let root = project(cx, &wb, &dir);
    open(cx, &wb, &root.join("web").join("OrderController.java"));
    ctrl_click(cx, &wb, "OrderService service");
    assert!(status(cx, &wb).starts_with("No language server is ready"));
}
