//! Extensions in the editor, with the real extension service: the Token Minimizer and TOML samples from docs/. The
//! tests of code extensions need Node.js 20 or newer and are skipped without it.
use super::super::feature_kit::{rig, Mocks, Rig};
use super::*;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext};
use std::path::{Path, PathBuf};

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("docs").join("examples").join("extensions").join(name)
}

fn node() -> bool {
    let v = std::process::Command::new("node").arg("--version").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let ok = v.trim_start_matches('v').split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m >= 20);
    if !ok {
        eprintln!("Node.js 20 or newer is not installed; skipping");
    }
    ok
}

/// Start with these sample extensions installed.
fn start<'a>(cx: &'a mut TestAppContext, name: &str, samples: &[PathBuf], settings: Value) -> (Rig, &'a mut VisualTestContext) {
    let (r, cx) = rig(cx, name, settings, Mocks::new());
    for s in samples {
        let info = r.services.call_blocking("ext:inspect", vec![json!(s.to_string_lossy())]).unwrap();
        r.services.call_blocking("ext:install", vec![info["token"].clone()]).unwrap();
    }
    r.wb.update(cx, |w, cx| w.start_extensions(cx));
    r.wait(cx, "extensions read", |w, _| w.features.ext.model.loaded && w.features.ext.model.list.len() == samples.len());
    (r, cx)
}

fn open(r: &Rig, cx: &mut VisualTestContext, name: &str, text: &str) {
    let f = r.dir.join(name);
    std::fs::write(&f, text).unwrap();
    let p = f.clone();
    r.wb.update(cx, |w, cx| w.open_path(p, cx));
    r.wait(cx, "file open", |w, _| w.state.doc().is_some_and(|d| d.doc.path.as_ref() == Some(&f)));
}

fn palette(r: &Rig, cx: &mut VisualTestContext, title: &str) {
    cx.simulate_keystrokes("ctrl-shift-p");
    cx.run_until_parked();
    cx.simulate_input(title);
    r.read(cx, |w, _| assert_eq!(w.state.command_title(w.state.palette.items[0]), title));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui::test]
fn the_token_minimizer_sample_end_to_end(cx: &mut TestAppContext) {
    if !node() {
        return;
    }
    let (r, cx) = start(cx, "native-ext-tokens", &[sample("token-minimizer")], json!({ "lsp.enabled": false }));
    let code = "// a comment that costs tokens\nfunction add(a, b) {\n    // add them\n    return a + b;\n}\n";
    open(&r, cx, "a.js", code);
    // it starts with the app and measures the open document
    let tokens = |w: &Workbench| w.tools.ext.status.values().find(|s| s.visible).map(|s| s.text.clone()).unwrap_or_default();
    r.wait(cx, "status bar item", |w, _| tokens(w).starts_with("Tokens ") && tokens(w).contains('→'));
    let before = r.read(cx, |w, _| tokens(w));

    // Ctrl+Alt+M, the key of its manifest
    cx.simulate_keystrokes("ctrl-alt-m");
    r.wait(cx, "copied", |_, cx| cx.read_from_clipboard().and_then(|c| c.text()).is_some_and(|t| t.contains("return a + b") && !t.contains("comment")));
    r.wait(cx, "told", |w, _| w.state.status.as_ref().is_some_and(|s| s.0.starts_with("Token Minimizer: Copied minimized file")));

    // from the command palette, for a selection typed a moment ago: the extension sees the newest text
    cx.simulate_keystrokes("ctrl-home");
    cx.simulate_input("let x = 1; // new\n");
    cx.simulate_keystrokes("up shift-end");
    palette(&r, cx, "Token Minimizer: Copy Minimized as Markdown");
    r.wait(cx, "markdown", |_, cx| cx.read_from_clipboard().and_then(|c| c.text()).is_some_and(|t| t.contains("a.js (lines 1-1)") && t.contains("```javascript\nlet x = 1;")));
    r.wait(cx, "status bar follows", |w, _| tokens(w) != before);

    // in place from the menu of the right mouse button, then the Undo button of its message
    cx.simulate_keystrokes("ctrl-home");
    let typed = r.read(cx, |w, _| w.state.doc().unwrap().doc.model.text());
    let at = r.read(cx, |w, _| {
        let l = w.layout.as_ref().unwrap();
        gpui::point(l.text_left + l.char_width * 3., l.bounds.top() + l.line_height * 0.5)
    });
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    r.read(cx, |w, _| assert!(w.menu_labels().ends_with(&["Copy Minimized for AI", "Copy Minimized as Markdown", "Minimize in Place"]), "{:?}", w.menu_labels()));
    r.click(cx, "menu-Minimize in Place");
    r.wait(cx, "minimized", |w, _| !w.state.doc().unwrap().doc.model.text().contains("add them"));
    r.wait(cx, "message", |w, _| w.tools.notices.open.iter().any(|n| n.text.starts_with("Token Minimizer: Minimized in place") && n.buttons == ["Undo"]));
    r.click(cx, "notice-Undo");
    r.wait(cx, "undone", |w, _| w.state.doc().unwrap().doc.model.text() == typed);

    // its list, and the click on the status bar item
    palette(&r, cx, "Token Minimizer: Choose Preset…");
    r.wait(cx, "presets", |w, cx| w.tools.pick.read(cx).labels() == ["code", "logs", "prompt", "json", "max"]);
    let pick = r.read(cx, |w, _| w.tools.pick.clone());
    pick.update(cx, |p, cx| p.finish(false, cx));
    let key = r.read(cx, |w, _| w.tools.ext.status.keys().next().cloned().unwrap());
    r.click(cx, &format!("ext-status-{key}"));
    r.wait(cx, "statistics", |w, _| w.tools.notices.open.iter().any(|n| n.text.contains("Language: C") && n.buttons == ["Copy Minimized"]));

    // switched off, everything it added is gone
    r.wb.update(cx, |w, cx| w.ext_set_enabled("textmason-samples.token-minimizer".into(), false, cx));
    r.wait(cx, "gone", |w, _| w.tools.ext.contributions.commands.is_empty() && w.tools.ext.status.is_empty());
    r.read(cx, |w, _| assert!(w.ext_menu().is_empty()));
}

#[gpui::test]
fn a_language_with_its_grammar_snippets_and_a_theme(cx: &mut TestAppContext) {
    let theme = tm_core::testing::temp_dir("native-ext-theme-src").join("night");
    std::fs::create_dir_all(&theme).unwrap();
    std::fs::write(theme.join("package.json"), json!({ "name": "night", "publisher": "me", "version": "1.0.0", "displayName": "Night", "engines": { "textmason": ">=0.1.0" }, "contributes": { "themes": [{ "id": "me-night", "label": "My Night", "path": "t.json" }] } }).to_string()).unwrap();
    std::fs::write(theme.join("t.json"), json!({ "base": "vs-dark", "colors": { "editor.background": "#010203" }, "rules": [{ "token": "comment", "foreground": "aabbcc" }] }).to_string()).unwrap();
    let (r, cx) = start(cx, "native-ext-declarative", &[sample("toml-language"), theme], json!({ "lsp.enabled": false }));
    open(&r, cx, "Cargo.toml", "[package] # note\nname = \"x\"\n");
    r.read(cx, |w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!(d.mode.id, "toml");
        let spans = d.line_syntax.as_ref().unwrap().highlight(d.model.rope(), 0);
        assert!(spans.iter().any(|(_, t)| *t == crate::syntax::Token::Comment), "{spans:?}");
    });
    cx.simulate_keystrokes("ctrl-end ctrl-/");
    r.read(cx, |w, _| assert!(w.state.doc().unwrap().doc.model.text().ends_with('#') || w.state.doc().unwrap().doc.model.text().ends_with("# ") || w.state.doc().unwrap().doc.model.line(2).is_empty()));

    // a snippet from the list
    let prefix = r.read(cx, |w, _| w.tools.ext.contributions.snippets[0].prefix.clone());
    cx.simulate_keystrokes("ctrl-end enter");
    cx.simulate_input(&prefix);
    r.wait(cx, "suggested", |w, _| w.lsp.completion.as_ref().is_some_and(|c| c.chosen().is_some_and(|i| i.label == prefix && i.snippet)));
    let before = r.read(cx, |w, _| w.state.doc().unwrap().doc.model.len_chars());
    cx.simulate_keystrokes("enter");
    r.read(cx, |w, _| {
        assert!(w.lsp.completion.is_none());
        let m = &w.state.doc().unwrap().doc.model;
        assert!(m.len_chars() != before && !m.text().contains("${"), "{}", m.text());
    });

    r.wb.update(cx, |w, cx| w.ext_choose_theme(cx));
    r.wait(cx, "themes", |w, cx| w.tools.pick.read(cx).labels() == ["My Night"]);
    let pick = r.read(cx, |w, _| w.tools.pick.clone());
    pick.update(cx, |p, cx| p.finish(true, cx));
    r.wait(cx, "theme in use", |w, _| w.state.theme.bg == 0x010203 && w.state.theme.syntax.comment == 0xaabbcc);
    r.wb.update(cx, |w, _| w.save_settings(json!({ "workbench.theme": "textmason-dark" })));
    r.wait(cx, "back", |w, _| w.state.theme == Theme::dark());
}

#[gpui::test]
fn providers_and_questions_of_a_running_extension(cx: &mut TestAppContext) {
    if !node() {
        return;
    }
    let dir = tm_core::testing::temp_dir("native-ext-code-src").join("kit");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("package.json"), json!({ "name": "kit", "publisher": "me", "version": "1.0.0", "displayName": "Kit", "main": "x.js", "engines": { "textmason": ">=0.1.0" }, "activationEvents": ["onLanguage:javascript"], "contributes": { "commands": [{ "id": "kit.ask", "title": "Ask" }] } }).to_string()).unwrap();
    std::fs::write(dir.join("x.js"), r#"
const tm = require('textmason');
exports.activate = () => {
  tm.languages.registerCompletionItemProvider('javascript', { provideCompletionItems: () => [{ label: 'kitWord', kind: 'function', insertText: 'kitWord($1)', snippet: true }] }, ['@']);
  tm.languages.registerHoverProvider('javascript', { provideHover: () => ({ contents: ['**kit** knows'] }) });
  tm.languages.registerDocumentFormattingEditProvider('javascript', { provideDocumentFormattingEdits: (doc) => [{ range: { startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 3 }, text: 'ok' }] });
  tm.commands.registerCommand('kit.ask', async () => {
    const name = await tm.window.showInputBox({ prompt: 'Your name', value: 'Ann' });
    await tm.editor.insertSnippet('hello ${1:' + name + '}!');
    const out = tm.window.createOutputChannel('Kit'); out.appendLine('done ' + name); out.show();
  });
};
"#).unwrap();
    let (r, cx) = start(cx, "native-ext-code", &[dir], json!({ "lsp.enabled": false }));
    open(&r, cx, "a.js", "xx\n");
    r.wait(cx, "providers", |w, _| w.tools.ext.providers.len() == 3);
    cx.simulate_keystrokes("shift-alt-f");
    r.wait(cx, "formatted", |w, _| w.state.doc().unwrap().doc.model.text() == "ok\n");
    r.wb.update(cx, |w, cx| w.show_hover(cx));
    r.wait(cx, "hover", |w, _| w.lsp.hover.as_ref().is_some_and(|h| h.text == "kit knows"));
    cx.simulate_keystrokes("ctrl-end");
    cx.simulate_input("@");
    r.wait(cx, "suggested", |w, _| w.lsp.completion.as_ref().is_some_and(|c| c.items[0].label == "kitWord"));
    cx.simulate_keystrokes("enter");
    r.read(cx, |w, _| assert_eq!(w.state.doc().unwrap().doc.model.text(), "ok\n@kitWord()"));

    cx.simulate_keystrokes("ctrl-end enter");
    palette(&r, cx, "Extension: Ask");
    r.dialog(cx, "Your name", &[("value", "Bo")], true);
    r.wait(cx, "inserted", |w, _| w.state.doc().unwrap().doc.model.text().ends_with("hello Bo!"));
    r.read(cx, |w, _| {
        let m = &w.state.doc().unwrap().doc.model;
        assert_eq!(m.slice(m.primary().range()), "Bo", "the first stop is selected");
    });
    r.wait(cx, "output shown", |w, _| w.tools.results.title == "Extension Output: Kit" && w.tools.results.text() == "done Bo");
}

/// The ids docs/EXTENSIONS.md and docs/KEYMAP.md give for `commands.executeCommand`.
#[test]
fn documented_command_ids_have_a_command() {
    for id in ["lsp.workspaceSymbol", "git.commitStaged", "git.pullRebase", "git.fetchAll", "debug.pause", "debug.addWatch", "view.hex", "edit.undo", "terminal.newWithShell"] {
        assert!(title_of_command(id).is_some(), "{id}");
    }
}
