use super::super::feature_kit::{rig, Mocks, Rig};
use super::*;
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;

fn open(r: &Rig, cx: &mut VisualTestContext, name: &str, text: &str) -> PathBuf {
    let f = r.dir.join(name);
    std::fs::write(&f, text).unwrap();
    let p = f.clone();
    r.wb.update(cx, |w, cx| w.open_path(p, cx));
    r.wait(cx, "file open", |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_ref() == Some(&f)));
    f
}

#[test]
fn anchors_paths_and_kinds() {
    assert_eq!(anchor("What's *new* in 1.2?"), "whats-new-in-12");
    assert_eq!(unescape("a%20b%zz%4"), "a b%zz%4");
    assert_eq!(tidy(Path::new("a/b/../c/./d")), PathBuf::from("a/c/d"));
    assert_eq!(kind("markdown", None), Some(Kind::Markdown));
    assert_eq!(kind("x", Some(Path::new("a.HTM"))), Some(Kind::Html));
    assert_eq!(kind("rust", Some(Path::new("a.rs"))), None);
}

#[gpui::test]
fn the_preview_follows_the_document(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-preview", json!({ "lsp.enabled": false }), Mocks::new());
    let other = open(&r, cx, "other file.txt", "x\n");
    cx.simulate_keystrokes("ctrl-k p");
    assert_eq!(r.status(cx), "Preview supports Markdown and HTML documents.");
    open(&r, cx, "a.md", "# One\n\ntext\n\n## The End\n");
    cx.simulate_keystrokes("ctrl-k p");
    let p = r.read(cx, |w, _| w.tools.preview.clone().unwrap());
    r.wait(cx, "drawn", |_, cx| p.read(cx).blocks.len() == 3);
    // the editor stays beside it and keeps the keyboard
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("- item");
    r.wait(cx, "live", |_, cx| matches!(p.read(cx).blocks.last(), Some(Block::List { items, .. }) if items.len() == 1));
    r.read(cx, |_, cx| assert_eq!(p.read(cx).list.item_count(), 4));

    // links
    p.update(cx, |p, cx| p.follow_link("#the-end", cx));
    p.update(cx, |p, cx| p.follow_link("https://example.com/x", cx));
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/x"));
    p.update(cx, |p, cx| p.follow_link("file:///etc/passwd", cx));
    assert_eq!(cx.opened_url().as_deref(), Some("https://example.com/x"), "only web and mail addresses");
    p.update(cx, |p, cx| p.follow_link("none.md", cx));
    cx.run_until_parked();
    assert_eq!(r.status(cx), "File not found: none.md");
    p.update(cx, |p, cx| p.follow_link("./other%20file.txt#l1", cx));
    r.wait(cx, "file from the link", |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_ref() == Some(&other)));

    // it says when its document is gone
    let i = r.read(cx, |w, _| w.state.docs.iter().position(|d| d.doc.title().starts_with("a.md")).unwrap());
    r.wb.update(cx, |w, cx| {
        w.state.docs.remove(i);
        w.state.activate(0);
        cx.notify();
    });
    r.wait(cx, "closed", |_, cx| p.read(cx).closed);
    r.click(cx, "preview-close");
    r.read(cx, |w, _| assert!(w.tools.preview.is_none()));
}

#[gpui::test]
fn html_goes_to_the_system_browser(cx: &mut TestAppContext) {
    let (r, cx) = rig(cx, "native-preview-html", json!({ "lsp.enabled": false }), Mocks::new());
    let f = open(&r, cx, "p q.html", "<h1>x</h1>\n");
    cx.simulate_keystrokes("ctrl-k p");
    assert_eq!(cx.opened_url(), Some(tm_lsp::path_to_uri(&f.to_string_lossy())));
    let status = r.status(cx);
    assert!(status.contains("p q.html was opened in the system browser") && !status.contains("not saved"), "{status}");
    r.read(cx, |w, _| assert!(w.tools.preview.is_none()));
}
