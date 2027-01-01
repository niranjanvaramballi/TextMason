//! Version 0.3.0 (the Tauri app) and this one share a settings folder. native/testdata/0.3.0 is one that 0.3.0 wrote:
//! session, unsaved text, recent files and settings come from the released Linux package, the rest is in its formats.
use super::actions;
use super::testkit::{open, text, wait_until};
use super::workbench::Workbench;
use crate::host::NativeHost;
use crate::services::Services;
use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let (from, to) = (e.path(), to.join(e.file_name()));
        if from.is_dir() {
            copy(&from, &to);
        } else {
            std::fs::copy(from, to).unwrap();
        }
    }
}

/// The sample has `@PROJ@` for the folder that was open.
fn place(v: &mut Value, project: &Path) {
    match v {
        Value::String(s) => {
            if let Some(rest) = s.strip_prefix("@PROJ@") {
                *s = project.join(rest.trim_start_matches('/')).to_string_lossy().trim_end_matches(std::path::MAIN_SEPARATOR).to_string();
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| place(v, project)),
        Value::Object(o) => o.values_mut().for_each(|v| place(v, project)),
        _ => {}
    }
}

/// The sample settings folder and the project it was used with: (settings, project).
fn sample(name: &str) -> (PathBuf, PathBuf) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let dir = std::fs::canonicalize(tm_core::testing::temp_dir(name)).unwrap();
    let dir = PathBuf::from(tm_trust::strip_verbatim(&dir.to_string_lossy()));
    let (data, project) = (dir.join("com.textmason.app"), dir.join("proj"));
    copy(&repo.join("native/testdata/0.3.0"), &data);
    copy(&repo.join("docs/examples/extensions/toml-language"), &data.join("extensions/textmason-samples.toml-language"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("main.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
    std::fs::write(project.join("notes.md"), "# Notes\n\nfirst line\n").unwrap();
    for sub in ["User", "HotExit"] {
        for e in std::fs::read_dir(data.join(sub)).unwrap().map(|e| e.unwrap().path()) {
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&e).unwrap()).unwrap();
            place(&mut v, &project);
            std::fs::write(&e, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        }
    }
    let id = tm_trust::identify(&project).unwrap();
    std::fs::write(data.join(tm_trust::FILE_NAME), json!({ "folders": [{ "path": id.path, "dev": id.dev, "ino": id.ino, "born": id.born, "at": 1 }] }).to_string()).unwrap();
    (data, project)
}

fn launch<'a>(cx: &'a mut TestAppContext, data: &Path) -> (Entity<Workbench>, Services, &'a mut VisualTestContext) {
    cx.executor().allow_parking();
    let (host, events) = NativeHost::with_user_data(data.to_path_buf());
    let services = Services::new(host).unwrap();
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let svc = services.clone();
    let (wb, cx) = cx.add_window_view(|_, cx| Workbench::new(svc, events, cx));
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    wb.update(cx, |w, cx| w.start(vec![], cx));
    wait_until(cx, &wb, "started", |w| w.ed.files.keeping && w.state.explorer.root.is_some());
    (wb, services, cx)
}

fn tabs(w: &Workbench) -> Vec<Vec<String>> {
    w.state.groups.list.iter().map(|g| g.tabs.iter().map(|t| w.state.docs[w.state.index_of(*t).unwrap()].doc.title()).collect()).collect()
}

fn doc_text(w: &Workbench, title: &str) -> String {
    w.state.docs.iter().find(|d| d.doc.title() == title).map(|d| d.doc.model.text()).unwrap_or_default()
}

#[gpui::test]
fn everything_in_a_0_3_0_folder_is_still_there(cx: &mut TestAppContext) {
    let (data, project) = sample("upgrade-open");
    let untouched = ["User/keybindings.json", "User/macros.json", "User/clips.json", "User/settings.json", "spelling.json", "workspace-trust.json", "extensions/extensions.json"];
    let read = |f: &str| std::fs::read_to_string(data.join(f)).unwrap();
    let before = untouched.map(read);
    let (wb, services, cx) = launch(cx, &data);

    // session and unsaved text
    wb.read_with(cx, |w, _| {
        assert_eq!(w.state.explorer.root.as_deref(), Some(&*project.to_string_lossy()));
        assert_eq!(tabs(w), [vec!["main.rs", "Untitled-1", "notes.md"], vec!["notes.md"]]);
        assert_eq!(w.state.groups.focused, 1);
        assert_eq!(doc_text(w, "main.rs"), "fn main() {\n    println!(\"hi\");\n}\n// unsaved line");
        assert_eq!(doc_text(w, "Untitled-1"), "draft that was never saved");
        assert!(w.state.docs.iter().filter(|d| d.doc.is_dirty()).count() == 2);
        // settings, recent files
        assert_eq!((&w.ed.settings["editor.fontSize"], &w.ed.settings["files.recentLimit"]), (&json!(17), &json!(7)));
        assert!(!w.state.theme.dark);
        assert_eq!(w.recent_paths().0, [project.clone()]);
        assert!(w.recent_paths().1.contains(&project.join("main.rs")));
        // stores
        let store = |name| super::editing::load_store(&services, name);
        let macros = crate::macros::saved(&store("macros"));
        assert_eq!((macros.len(), macros[0].name.as_str(), macros[0].steps.len()), (1, "Bang", 1));
        assert_eq!(store("clips")["groups"][0]["clips"][0]["name"], "Greeting");
        assert!(w.shortcuts().iter().any(|(t, keys)| t.contains("UPPERCASE") && keys.contains("Ctrl+Alt+U")), "the user's shortcut");
    });
    assert_eq!(std::fs::read_to_string(project.join("main.rs")).unwrap(), "fn main() {\n    println!(\"hi\");\n}\n", "unsaved text is not written to the file");

    // trust, words, extensions
    assert!(tm_trust::is_trusted(services.host(), &project));
    let list = services.call_blocking("ext:list", vec![]).unwrap();
    let ext = list.as_array().and_then(|l| l.iter().find(|e| e["id"] == "textmason-samples.toml-language")).unwrap_or_else(|| panic!("not in {list}")).clone();
    assert_eq!((&ext["enabled"], &ext["errors"]), (&json!(true), &json!([])));

    // the shortcut works
    let notes = project.join("notes.md");
    open(cx, &wb, &notes);
    cx.simulate_keystrokes("ctrl-a ctrl-alt-u");
    assert_eq!(text(cx, &wb), "# NOTES\n\nFIRST LINE\n");
    cx.simulate_keystrokes("ctrl-z");

    wb.update(cx, |w, _| w.save_session_now());
    for (f, old) in untouched.iter().zip(&before) {
        assert_eq!(&read(f), old, "{f} was changed");
    }
}

#[gpui::test]
fn the_folder_survives_a_second_start(cx: &mut TestAppContext) {
    let (data, _) = sample("upgrade-again");
    let (wb, services, first) = launch(cx, &data);
    let before = wb.read_with(first, |w, _| tabs(w));
    // unsaved text is journalled again under the ids of this version
    wait_until(first, &wb, "journals", |_| std::fs::read_dir(data.join("HotExit")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("native-") && e.path().extension().is_some_and(|x| x == "json")).count() == 2);
    assert!(first.simulate_close(), "closing does not ask: the text is kept");
    drop(services);
    let (wb, _svc, second) = launch(cx, &data);
    wb.read_with(second, |w, _| {
        assert_eq!(tabs(w), before);
        assert_eq!(doc_text(w, "Untitled-1"), "draft that was never saved");
        assert!(doc_text(w, "main.rs").ends_with("// unsaved line"));
    });
}
