//! Acceptance steps for extensions, with the samples from docs/ and the real extension host (Node.js). The ids are those
//! of docs/native/UAT-MAP.md.
#![cfg(feature = "test-support")]
#[path = "support/uat.rs"]
mod uat;
use gpui::TestAppContext;
use std::path::{Path, PathBuf};
use std::process::Command;
use textmason_native::syntax::Token;
use uat::*;

const TOML: &str = "textmason-samples.toml-language";
const COUNT: &str = "textmason-samples.word-count-plus";

fn sample(name: &str) -> PathBuf {
    at(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), "docs/examples/extensions").join(name)
}

fn node() -> bool {
    let v = Command::new("node").arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    available("Node.js 20 or newer", v.trim_start_matches('v').split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m >= 20))
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 == 1 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 }))
}

/// A .zip of a folder without subfolders, below `prefix`, stored without compression.
fn zip_folder(dir: &Path, prefix: &str) -> Vec<u8> {
    let (mut out, mut central, mut count) = (vec![], vec![], 0u16);
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let (name, data) = (format!("{prefix}/{}", e.file_name().to_string_lossy()), std::fs::read(e.path()).unwrap());
        // version, flags (UTF-8 names), stored, time and date, checksum, both sizes, name and extra lengths
        let mut about = vec![];
        for n in [20u16, 0x800, 0, 0, 0x21] {
            about.extend(n.to_le_bytes());
        }
        for n in [crc32(&data), data.len() as u32, data.len() as u32] {
            about.extend(n.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend(0u16.to_le_bytes());
        central.extend(b"PK\x01\x02\x14\x00");
        central.extend(&about);
        central.extend([0; 10]);
        central.extend((out.len() as u32).to_le_bytes());
        central.extend(name.as_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(about);
        out.extend(name.as_bytes());
        out.extend(data);
        count += 1;
    }
    let at = out.len() as u32;
    out.extend(&central);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// What the question before an install says.
fn question(a: &mut App, title: &str) -> String {
    a.wait(title, |w, cx| w.features.dialog.read(cx).form().is_some_and(|f| f.title == title));
    a.read(|w, cx| {
        let f = w.features.dialog.read(cx).form().unwrap();
        format!("{}\n{}", f.detail.join("\n"), f.warning)
    })
}

fn installed(a: &mut App, id: &str) {
    a.wait(id, |w, _| w.features.ext.model.list.iter().any(|x| x.id == id));
}

fn install_toml(a: &mut App) {
    a.palette("Extensions: Install from Folder…");
    a.choose_paths(&[&sample("toml-language")]);
    let asked = question(a, "Install TOML Language 1.0.0?");
    assert!(asked.contains("No special permissions") && asked.contains("declarative"), "{asked}");
    a.keys("enter");
    installed(a, TOML);
}

fn install_count(a: &mut App) {
    let zip = a.dir.join("word-count-plus.zip");
    write(&zip, zip_folder(&sample("word-count-plus"), "word-count-plus"));
    a.palette("Extensions: Install from .zip…");
    a.choose_paths(&[&zip]);
    let asked = question(a, "Install Word Count Plus 1.0.0?");
    assert!(asked.contains("cannot fully sandbox"), "{asked}");
    a.keys("enter");
    installed(a, COUNT);
}

/// FR-EXT-01, FR-EXT-03, FR-EXT-04, and FR-EXT-10 for an extension without code
#[gpui::test]
fn fr_ext_01_03_04_a_language_from_a_folder(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-ext-toml");
    install_toml(&mut a);
    let f = a.dir.join("sample.toml");
    write(&f, "# config\n[package]\nname = \"demo\"\nversion = 3\n");
    a.open_text(&f);
    a.read(|w, _| {
        let d = &w.state.doc().unwrap().doc;
        assert_eq!(d.mode.id, "toml");
        let kinds = |line: usize| d.line_syntax.as_ref().unwrap().highlight(d.model.rope(), line).into_iter().map(|s| s.1).collect::<Vec<_>>();
        assert!(kinds(0).contains(&Token::Comment), "{:?}", kinds(0));
        assert!(!kinds(1).is_empty() && !kinds(2).is_empty(), "the table and the key have colours: {:?} {:?}", kinds(1), kinds(2));
    });
    a.keys("ctrl-home down down ctrl-/");
    assert_eq!(a.text().lines().nth(2), Some("# name = \"demo\""));

    a.new_doc("");
    a.palette("Language: Change Language Mode…");
    a.choose("TOML");
    a.type_("tabl");
    a.keys("ctrl-space");
    a.wait("snippet offered", |w, _| w.lsp.completion.as_ref().is_some_and(|c| c.shown.iter().any(|i| c.items[*i].label == "table" && c.items[*i].snippet)));
    a.keys("escape");

    a.palette("Extensions: Uninstall Extension…");
    a.choose("TOML Language");
    a.dialog("Uninstall", &[], true);
    a.wait("gone", |w, _| w.features.ext.model.loaded && w.features.ext.model.list.is_empty());
}

/// FR-EXT-02, FR-EXT-05 to FR-EXT-10
#[gpui::test]
fn fr_ext_02_05_to_10_an_extension_with_code_from_install_to_uninstall(cx: &mut TestAppContext) {
    let mut a = start(cx, "uat-ext-count");
    if !node() {
        return;
    }
    install_toml(&mut a);
    install_count(&mut a);

    a.new_doc("one two three four five");
    let words = |w: &textmason_native::ui::workbench::Workbench| w.tools.ext.status.values().find(|s| s.visible).map(|s| s.text.clone()).unwrap_or_default();
    a.wait("status bar item", |w, _| words(w) == "Words: 5");
    a.palette("Word Count: Count Words");
    a.until("message", |a| a.status().contains("Word Count Plus: 5 words") || a.read(|w, _| w.tools.notices.open.iter().any(|n| n.text.contains("Word Count Plus: 5 words"))));
    a.keys("ctrl-a");
    a.type_("a b c d e f g");
    a.wait("item follows the text", |w, _| words(w) == "Words: 7");

    a.new_doc("Extension extensible extensions\nexte");
    a.keys("ctrl-space");
    a.wait("words of the extension", |w, _| {
        let Some(c) = &w.lsp.completion else { return false };
        let from = |label: &str| c.shown.iter().any(|i| c.items[*i].label == label && c.items[*i].detail.contains("Word Count Plus"));
        from("extensible") && from("extensions")
    });
    a.keys("escape");

    a.keys("ctrl-shift-x");
    if a.read(|w, _| w.features.ext.model.selected.as_deref() != Some(COUNT)) {
        a.click(&format!("ext-{COUNT}"));
    }
    a.read(|w, _| {
        assert_eq!(w.state.side_view, textmason_native::state::SideView::Extensions);
        let list = &w.features.ext.model.list;
        assert!(list.iter().any(|x| x.name == "TOML Language"));
        let x = list.iter().find(|x| x.id == COUNT).unwrap();
        assert_eq!((x.name.as_str(), x.status()), ("Word Count Plus", "active"));
        assert!(x.contributes.iter().any(|(k, v)| *k == "Commands" && v.contains("wordCountPlus.count")), "{:?}", x.contributes);
        assert!(x.contributes.iter().any(|(k, v)| *k == "Starts on" && v.contains("onStartup")), "{:?}", x.contributes);
    });
    // its details are on screen
    a.spot(&format!("ext-uninstall-{COUNT}"));

    a.palette("Extensions: Disable Extension…");
    a.choose("Word Count Plus");
    a.wait("switched off", |w, _| w.tools.ext.status.is_empty() && !w.tools.ext.contributions.commands.iter().any(|c| c.id == "wordCountPlus.count") && w.features.ext.model.list.iter().any(|x| x.id == COUNT && !x.enabled));

    for name in ["Word Count Plus", "TOML Language"] {
        a.palette("Extensions: Uninstall Extension…");
        a.choose(name);
        a.dialog("Uninstall", &[], true);
        a.wait(name, |w, _| !w.features.ext.model.list.iter().any(|x| x.name == name));
    }
    let left: Vec<String> = std::fs::read_dir(a.dir.join("ud").join("extensions")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.starts_with('.') && n != "extensions.json").collect();
    assert!(left.is_empty(), "{left:?}");
}
