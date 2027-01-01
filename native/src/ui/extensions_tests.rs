//! The Extensions view on the real extension service. The marketplace index comes from its on-disk cache and the
//! "download" from the sample package in docs/, so nothing reaches the network, and no test needs Node.js.
use super::super::feature_kit::{rig, Mocks, Rig};
use super::super::testkit::wait_for;
use crate::extensions::Tab;
use gpui::TestAppContext;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const TOML: &str = "textmason-samples.toml-language";
const URL: &str = "https://127.0.0.1:1/index.json";

fn sample_zip() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("docs").join("marketplace").join("dist").join(format!("{TOML}-1.0.0.zip"))
}

/// Write the marketplace cache as tm-ext does after fetching the index just now.
fn cache_index(r: &Rig, version: &str) {
    let entry = |id: &str, name: &str, version: &str, engine: &str, permissions: Value| {
        json!({
            "id": id, "name": name, "publisher": "textmason-samples", "description": "A sample", "version": version, "engines": { "textmason": engine },
            "permissions": permissions, "download": "https://127.0.0.1:1/x.zip", "sha256": "0".repeat(64), "size": 10, "homepage": "https://example.com/x",
        })
    };
    let index = json!({ "schema": 1, "extensions": [
        entry(TOML, "TOML Language", version, ">=0.1.0 <1", json!([])),
        entry("textmason-samples.future", "Future Thing", "9.0.0", ">=99.0.0", json!(["network"])),
        { "id": "broken" },
    ] });
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    std::fs::write(r.dir.join("ud").join("marketplace-cache.json"), json!({ "url": URL, "fetchedAt": now, "index": index }).to_string()).unwrap();
}

#[gpui::test]
fn marketplace_install_update_disable_and_uninstall(cx: &mut TestAppContext) {
    let mut mocks = Mocks::new();
    mocks.market_zip = Some(sample_zip());
    let (r, cx) = rig(cx, "native-ext", json!({ "extensions.marketplaceUrl": URL }), mocks);
    cache_index(&r, "1.0.0");
    cx.simulate_keystrokes("ctrl-shift-x");
    r.wait(cx, "installed list", |w, _| w.features.ext.model.loaded);
    r.click(cx, "ext-tab-market");
    r.wait(cx, "catalog", |w, _| w.features.ext.model.market.as_ref().is_some_and(|m| m.cards.len() == 2 && m.skipped == 1));
    let search = r.read(cx, |w, _| w.features.ext.search.clone());
    search.update(cx, |f, cx| f.set_text("future", cx));
    cx.run_until_parked();
    let install: &'static str = Box::leak(format!("ext-install-{TOML}").into_boxed_str());
    assert!(cx.debug_bounds(install).is_none(), "the search hides the other card");
    assert!(cx.debug_bounds("ext-install-textmason-samples.future").is_none(), "needs a newer TextMason");
    search.update(cx, |f, cx| f.set_text("toml", cx));

    // cancelling installs nothing
    r.click(cx, install);
    r.dialog(cx, "Install TOML Language 1.0.0?", &[], false);
    r.wait(cx, "cancelled", |w, _| w.features.ext.model.installing.is_empty());
    r.read(cx, |w, _| assert!(w.features.ext.model.list.is_empty()));
    r.click(cx, install);
    r.dialog(cx, "Install TOML Language 1.0.0?", &[], true);
    r.wait(cx, "installed", |w, _| w.features.ext.model.list.iter().any(|x| x.id == TOML) && w.features.ext.model.market.as_ref().unwrap().cards[0].installed.is_some());
    assert!(r.status(cx).contains("Installed TOML Language 1.0.0"));
    assert!(r.asked.lock().unwrap().is_empty(), "no risky permission, no second question");

    // a newer version in the index is offered in both tabs
    cache_index(&r, "1.1.0");
    r.wb.update(cx, |w, cx| w.ext_load_market(false, cx));
    // the card has it from the index, the list of what is installed from the service, which may know it first
    r.wait(cx, "update offered", |w, _| w.features.ext.model.updates() == 1 && w.features.ext.model.market.as_ref().is_some_and(|m| m.cards[0].update));
    r.click(cx, install);
    r.wait(cx, "update question", |w, app| w.features.dialog.read(app).form().is_some_and(|f| f.detail.iter().any(|d| d.contains("replaces version 1.0.0"))));
    r.dialog(cx, "Install TOML Language", &[], false);

    r.wb.update(cx, |w, cx| {
        w.features.ext.model.selected = Some(TOML.into());
        w.show_extensions(Tab::Installed, cx);
    });
    r.click(cx, &format!("ext-toggle-{TOML}"));
    r.wait(cx, "disabled", |w, _| w.features.ext.model.list.first().is_some_and(|x| !x.enabled && x.status() == "disabled"));
    r.click(cx, &format!("ext-toggle-{TOML}"));
    r.wait(cx, "enabled", |w, _| w.features.ext.model.list.first().is_some_and(|x| x.enabled));
    r.click(cx, &format!("ext-uninstall-{TOML}"));
    r.dialog(cx, &format!("Uninstall {TOML}?"), &[], true);
    r.wait(cx, "uninstalled", |w, _| w.features.ext.model.list.is_empty() && w.features.ext.model.selected.is_none());

    // the index server is not reachable: the saved list stays, marked as offline
    // (Refresh is not lost when the list is just being loaded)
    r.wb.update(cx, |w, cx| {
        w.ext_load_market(false, cx);
        w.ext_load_market(true, cx);
    });
    r.wait(cx, "offline list", |w, _| w.features.ext.model.market.as_ref().is_some_and(|m| m.offline.is_some() && m.cards.len() == 2));
}

#[gpui::test]
fn code_extensions_ask_for_permissions_and_report_missing_node(cx: &mut TestAppContext) {
    let mut mocks = Mocks::new();
    mocks.fake("ext:activate", |_| Some(Err("Node.js is required to run extensions (install it from nodejs.org or set \"node.path\" in settings)".into())));
    let answers: Arc<Mutex<Vec<Value>>> = Default::default();
    let log = answers.clone();
    mocks.fake("ext:respond", move |a| {
        log.lock().unwrap().push(json!(a));
        Some(Ok(json!(true)))
    });
    let (r, cx) = rig(cx, "native-ext-code", json!({}), mocks);
    let src = r.dir.join("runner");
    std::fs::create_dir_all(&src).unwrap();
    let pkg = json!({ "name": "runner", "publisher": "me", "displayName": "Runner", "version": "1.0.0", "main": "m.js", "engines": { "textmason": ">=0.1.0 <1" }, "activationEvents": ["onStartup"], "permissions": ["process.spawn"] });
    std::fs::write(src.join("package.json"), pkg.to_string()).unwrap();
    std::fs::write(src.join("m.js"), "exports.activate = () => {};").unwrap();

    r.wb.update(cx, |w, cx| {
        w.show_extensions(Tab::Installed, cx);
        w.ext_install_from_disk(true, cx);
    });
    cx.run_until_parked();
    let chosen = src.clone();
    cx.simulate_path_prompt_response(move |_| Some(vec![chosen]));
    r.wait(cx, "question", |w, app| {
        w.features.dialog.read(app).form().is_some_and(|f| f.warning.contains("runs code") && f.detail.iter().any(|d| d.starts_with("• process.spawn: ")))
    });
    r.dialog(cx, "Install Runner 1.0.0?", &[], true);
    r.wait(cx, "Node.js message", |w, _| w.features.ext.model.node_problem.as_ref().is_some_and(|p| p.contains("nodejs.org")));
    assert_eq!(r.asked.lock().unwrap().len(), 1, "programs and the network need a second, native confirmation");

    // the banner leads to the setting
    r.click(cx, "ext-node");
    r.wait(cx, "node.path setting", |w, app| w.features.settings.model.open && w.features.settings.search.read(app).text() == "node.path");

    // requests of an extension always get an answer
    let host = r.services.host().clone();
    let request = |rid: u64, method: &str, params: Value| tm_core::Host::emit(&host, "ext:event", json!({ "type": "request", "rid": rid, "ext": "me.runner", "method": method, "params": params }));
    request(1, "message.show", json!({ "severity": "info", "message": "hello", "items": [] }));
    request(2, "clipboard.write", json!({ "text": "from ext" }));
    request(3, "nope.method", json!({}));
    wait_for(cx, "answers", |_| answers.lock().unwrap().len() == 3);
    assert!(r.status(cx).contains("Runner: hello"));
    assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("from ext"));
    assert!(answers.lock().unwrap().iter().any(|a| a[0] == 3 && a[1]["error"].as_str().unwrap().contains("not available")));

    r.wb.update(cx, |w, cx| w.ext_set_enabled("me.runner".into(), false, cx));
    r.wait(cx, "message gone", |w, _| w.features.ext.model.node_problem.is_none() && !w.features.ext.model.runs_code());
}
