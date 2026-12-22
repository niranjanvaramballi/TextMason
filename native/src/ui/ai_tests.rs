//! The AI view against a mock Messages API on 127.0.0.1 and an in-memory key store.
use super::super::feature_kit::{rig, AiServer, Answer, Mocks};
use crate::document::Document;
use gpui::TestAppContext;
use serde_json::json;
use tm_ai::secrets::SecretStore;

const KEY: &str = "sk-ant-test-SECRET";

#[gpui::test]
fn chat_with_key_entry_selection_insert_and_copy(cx: &mut TestAppContext) {
    let server = AiServer::start(vec![Answer::Text(vec!["Use **this**:\n", "```rust\nlet b", " = 2;\n```"]), Answer::Text(vec!["ok"])]);
    let mocks = Mocks::with_ai(&server.base);
    let keys = mocks.ai_keys.clone();
    let (r, cx) = rig(cx, "native-ai", json!({}), mocks);
    r.wb.update(cx, |w, cx| {
        w.state.add(Document::open("/virtual/a.rs".into(), "let a = 1;\n", "utf8".into(), false, "LF"));
        w.state.doc_mut().unwrap().doc.model.select_all();
        cx.notify();
    });
    cx.simulate_keystrokes("ctrl-shift-i");
    r.wait(cx, "key looked up", |w, _| w.features.ai.model.has_key == Some(false));

    // without a key, sending asks for one and keeps the message
    r.click(cx, "ai-include");
    cx.simulate_input("what is this");
    cx.simulate_keystrokes("enter");
    r.dialog(cx, "Claude API Key", &[("key", KEY)], true);
    r.wait(cx, "key saved", |w, _| w.features.ai.model.has_key == Some(true));
    assert_eq!(keys.get(tm_ai::KEY_NAME).as_deref(), Some(KEY));
    assert_eq!(r.read(cx, |w, app| w.features.ai.input.read(app).text()), "what is this");

    r.click(cx, "ai-send");
    r.wait(cx, "reply finished", |w, _| w.features.ai.model.turns.len() == 2 && !w.features.ai.model.running());
    r.read(cx, |w, app| {
        let t = &w.features.ai.model.turns;
        assert_eq!((t[1].error.as_deref(), t[1].text.as_str(), t[1].usage), (None, "Use **this**:\n```rust\nlet b = 2;\n```", Some((11, 7))));
        assert_eq!(t[0].context.as_ref().unwrap().label(), "a.rs · Rust · 2 lines selected");
        assert_eq!(w.features.ai.input.read(app).text(), "");
    });
    {
        let seen = server.seen.lock().unwrap();
        assert!(seen[0].0.contains(&format!("x-api-key: {}", KEY.to_lowercase())));
        let sent = seen[0].1["messages"][0]["content"].as_str().unwrap();
        assert!(sent.contains("File: a.rs") && sent.contains("let a = 1;") && sent.ends_with("what is this") && !sent.contains("/virtual"));
    }

    // the code block goes to the clipboard, then over the selection as one undo step
    r.click(cx, "ai-code-copy-1001");
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("let b = 2;"));
    r.click(cx, "ai-code-insert-1001");
    r.read(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "let b = 2;"));
    cx.simulate_keystrokes("ctrl-z");
    r.read(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "let a = 1;\n"));

    // without "Include selection" nothing from the editor is sent
    r.click(cx, "ai-include");
    r.wb.update(cx, |w, cx| {
        w.features.ai.input.update(cx, |f, cx| f.set_text("again", cx));
        w.ai_send(cx);
    });
    r.wait(cx, "second reply", |w, _| w.features.ai.model.turns.len() == 4 && !w.features.ai.model.running());
    let body = server.seen.lock().unwrap()[1].1.clone();
    assert_eq!(body["messages"].as_array().unwrap().len(), 3);
    assert_eq!(body["messages"][2]["content"], "again");
    r.read(cx, |w, _| assert_eq!(w.features.ai.model.turns[3].text, "ok"));

    // the key is in no file, status message or transcript
    assert_eq!(r.files_with(KEY), Vec::<std::path::PathBuf>::new());
    assert!(!r.status(cx).contains(KEY));
    r.read(cx, |w, _| assert!(!format!("{:?}", w.features.ai.model.turns).contains(KEY)));
}

#[gpui::test]
fn stop_errors_and_model_choice(cx: &mut TestAppContext) {
    let server = AiServer::start(vec![Answer::Hang(vec!["partial"]), Answer::Status(401, json!({ "type": "error", "error": { "type": "authentication_error", "message": "invalid x-api-key" } }))]);
    let mocks = Mocks::with_ai(&server.base);
    mocks.ai_keys.set(tm_ai::KEY_NAME, KEY).unwrap();
    let (r, cx) = rig(cx, "native-ai-stop", json!({}), mocks);
    r.wb.update(cx, |w, cx| w.show_ai(cx));
    r.wait(cx, "key found", |w, _| w.features.ai.model.has_key == Some(true));

    let input = r.read(cx, |w, _| w.features.ai.input.clone());
    cx.run_until_parked();
    cx.update(|window, cx| assert!(gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window)));
    r.wb.update(cx, |w, cx| w.ai_choose_model(cx));
    r.dialog(cx, "AI Model", &[("model", "claude-test-2")], true);
    r.wait(cx, "model saved", |w, _| tm_files::settings(w.services.host())["ai.model"] == "claude-test-2");

    cx.simulate_input("long story");
    cx.simulate_keystrokes("enter");
    r.wait(cx, "text streams in", |w, _| w.features.ai.model.turns.last().is_some_and(|t| t.pending && t.text == "partial"));
    assert_eq!(server.seen.lock().unwrap()[0].1["model"], "claude-test-2");
    r.click(cx, "ai-stop");
    r.wait(cx, "stopped", |w, _| !w.features.ai.model.running());
    r.read(cx, |w, _| assert!(w.features.ai.model.turns[1].cancelled && w.features.ai.model.turns[1].text == "partial"));

    r.wb.update(cx, |w, cx| {
        w.features.ai.input.update(cx, |f, cx| f.set_text("next", cx));
        w.ai_send(cx);
    });
    r.wait(cx, "rejected key", |w, _| w.features.ai.model.turns.last().is_some_and(|t| t.needs_key));
    r.read(cx, |w, _| assert!(!w.features.ai.model.turns[3].error.as_ref().unwrap().contains(KEY)));
    r.click(cx, "ai-fix-key-3");
    r.dialog(cx, "Claude API Key", &[("clear", "true")], true);
    r.wait(cx, "key removed", |w, _| w.features.ai.model.has_key == Some(false));

    r.click(cx, "ai-new");
    r.read(cx, |w, _| assert!(w.features.ai.model.turns.is_empty()));
    r.wb.update(cx, |w, cx| w.ai_explain_selection(cx));
    assert!(r.status(cx).contains("Select some code"));
    r.wb.update(cx, |w, _| w.save_settings(json!({ "ai.enabled": false })));
    r.wait(cx, "turned off", |w, _| !w.features.ai.enabled);
    r.click(cx, "ai-enable");
    r.wait(cx, "turned on", |w, _| w.features.ai.enabled);
}
