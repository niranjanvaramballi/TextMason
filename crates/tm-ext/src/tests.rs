//! Integration tests: the service through its channels, with real extension folders and archives, and a real
//! Node.js extension host when `node` (22.15 or newer) is on this machine; those tests are skipped without it.
use super::*;
use crate::node::{find_node, parse_node_version, version_supported};
use crate::zip::tests::{make_zip, Z};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tm_core::testing::{link_dir, link_file, make_executable, real_path, temp_dir, MockHost};

type Answer = Arc<dyn Fn(&str, &Value) -> Option<Result<Value, String>> + Send + Sync>;

/// MockHost plus a fake UI that answers `request` events, like the JavaScript tests' renderer.
#[derive(Clone)]
struct T {
    mock: Arc<MockHost>,
    svc: Arc<OnceLock<Arc<Service>>>,
    answer: Arc<Mutex<Answer>>,
}

impl Host for T {
    fn emit(&self, c: &str, p: Value) {
        if p["type"] == "request" {
            if let (Some(svc), Some(r)) = (self.svc.get().cloned(), (self.answer.lock().unwrap().clone())(p["method"].as_str().unwrap_or(""), &p["params"])) {
                let rid = p["rid"].as_u64().unwrap();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(5));
                    let payload = match r {
                        Ok(v) => json!({ "result": v }),
                        Err(e) => json!({ "error": e }),
                    };
                    svc.respond(rid, &payload);
                });
            }
        }
        self.mock.emit(c, p)
    }
    fn user_data(&self) -> PathBuf {
        self.mock.user_data()
    }
    fn ask(&self, t: &str, d: &str, b: &[&str]) -> usize {
        self.mock.ask(t, d, b)
    }
}

fn system_node() -> Option<PathBuf> {
    let node = find_node(None, &std::env::var("PATH").unwrap_or_default(), tm_core::platform(), None, |p| p.is_file())?;
    let out = std::process::Command::new(&node).arg("--version").output().ok()?;
    parse_node_version(&String::from_utf8_lossy(&out.stdout)).filter(|v| version_supported(*v)).map(|_| node)
}

struct Rig {
    host: T,
    ctx: Ctx,
    clip: Arc<Mutex<String>>,
}

fn default_answer(clip: Arc<Mutex<String>>) -> Answer {
    Arc::new(move |method, p| {
        Some(Ok(match method {
            "message.show" => p["items"].get(0).cloned().unwrap_or(Value::Null),
            "quickPick" => json!(0),
            "inputBox" => json!("typed"),
            "command.execute" => json!(format!("renderer ran {}", p["command"].as_str().unwrap_or(""))),
            "editor.edit" => json!(true),
            "clipboard.read" => json!(clip.lock().unwrap().clone()),
            "clipboard.write" => {
                *clip.lock().unwrap() = p["text"].as_str().unwrap_or("").to_string();
                json!(true)
            }
            _ => return None,
        }))
    })
}

impl Rig {
    fn new(node: Option<PathBuf>) -> Rig {
        Self::with(node, |_| {})
    }
    fn with(node: Option<PathBuf>, tweak: impl FnOnce(&mut Ctx)) -> Rig {
        let clip = Arc::new(Mutex::new("clip-text".to_string()));
        let host = T { mock: Arc::new(MockHost::new(temp_dir("ext-ud"))), svc: Arc::new(OnceLock::new()), answer: Arc::new(Mutex::new(default_answer(clip.clone()))) };
        fs::create_dir_all(host.user_data().join("User")).unwrap();
        fs::write(host.user_data().join("User/settings.json"), r#"{ "wordCountPlus.minWordLength": 1, "x.size": 9 }"#).unwrap();
        let mut ctx = Ctx {
            node: Some(node.unwrap_or_else(|| PathBuf::from("/nonexistent/node"))),
            restart_delay: Duration::from_millis(50),
            renderer_timeout: Duration::from_millis(300),
            ..Ctx::system()
        };
        ctx.app_version = "0.1.0".into();
        tweak(&mut ctx);
        let rig = Rig { host, ctx, clip };
        let _ = rig.host.svc.set(service(&rig.host, &rig.ctx));
        rig
    }
    fn with_answer(self, answer: Answer) -> Rig {
        *self.host.answer.lock().unwrap() = answer;
        self
    }
    fn svc(&self) -> Arc<Service> {
        self.host.svc.get().unwrap().clone()
    }
    async fn call(&self, ch: &str, args: Value) -> Res {
        handle_with(&self.host, &self.ctx, ch, args.as_array().unwrap()).await.expect("ext channel")
    }
    async fn ok(&self, ch: &str, args: Value) -> Value {
        self.call(ch, args).await.unwrap_or_else(|e| panic!("{ch}: {e}"))
    }
    async fn err(&self, ch: &str, args: Value) -> String {
        self.call(ch, args).await.expect_err(ch)
    }
    async fn install(&self, src: &Path) -> Result<Value, String> {
        let info = self.call("ext:inspect", json!([src.to_string_lossy()])).await?;
        self.call("ext:install", json!([info["token"]])).await
    }
    fn events(&self) -> Vec<Value> {
        self.host.mock.events_named("ext:event")
    }
    fn notes(&self, method: &str) -> Vec<Value> {
        self.events().into_iter().filter(|e| e["type"] == "notify" && e["method"] == method).map(|e| e["params"].clone()).collect()
    }
    fn logs(&self) -> String {
        self.events().iter().filter(|e| e["type"] == "log").map(|e| e["text"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>().join("\n")
    }
    fn state_of(&self, id: &str) -> String {
        self.svc().list().as_array().unwrap().iter().find(|x| x["id"] == id).map(|x| x["state"].as_str().unwrap().to_string()).unwrap_or_default()
    }
    fn root(&self) -> PathBuf {
        self.host.user_data().join("extensions")
    }
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(10) {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("condition not met in time: {what}");
}

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/extensions")
}

fn write_ext(dir: &Path, pkg: Value, files: &[(&str, &str)]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let mut p = json!({ "publisher": "test", "version": "1.0.0", "engines": { "textmason": "^0.1.0" } });
    p.as_object_mut().unwrap().extend(pkg.as_object().unwrap().clone());
    fs::write(dir.join("package.json"), p.to_string()).unwrap();
    for (f, s) in files {
        let path = dir.join(f);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, s).unwrap();
    }
    dir.to_path_buf()
}

fn zip_folder(dir: &Path, prefix: &str) -> Vec<u8> {
    fn walk(d: &Path, rel: &str, out: &mut Vec<Z>, prefix: &str) {
        for e in fs::read_dir(d).unwrap().map(Result::unwrap) {
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{}", e.file_name().to_string_lossy()) };
            if e.file_type().unwrap().is_dir() {
                walk(&e.path(), &r, out, prefix);
            } else {
                out.push(Z { name: format!("{prefix}{r}"), data: fs::read(e.path()).unwrap(), ..Default::default() });
            }
        }
    }
    let mut entries = vec![];
    walk(dir, "", &mut entries, prefix);
    make_zip(&entries, false)
}

/// Tests with a running host share this; `shutdown()` stops every host in the process, so its test takes it alone.
static GATE: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

macro_rules! need_node {
    () => {
        match system_node() {
            Some(n) => (n, GATE.read().await),
            None => {
                eprintln!("skipped: Node.js 22.15+ is not installed on this machine");
                return;
            }
        }
    };
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn samples_install_contribute_activate_round_trip_disable_enable_uninstall() {
    let (node, _gate) = need_node!();
    let r = Rig::new(Some(node));
    let svc = r.svc();
    let info = r.ok("ext:inspect", json!([samples().join("toml-language").to_string_lossy()])).await;
    assert_eq!(info["id"], "textmason-samples.toml-language");
    assert_eq!((info["permissions"].clone(), info["hasCode"].clone(), info["replaces"].clone()), (json!([]), json!(false), Value::Null));
    r.ok("ext:install", json!([info["token"]])).await;
    assert_eq!(r.ok("ext:activate", json!(["onStartup"])).await, json!([]));
    assert!(svc.host_pid().is_none(), "declarative extensions never start the host");
    let c = r.ok("ext:contributions", json!([])).await;
    let toml = c["languages"].as_array().unwrap().iter().find(|l| l["id"] == "toml").unwrap().clone();
    assert_eq!(toml["extensions"], json!([".toml"]));
    assert_eq!(toml["configuration"]["comments"]["lineComment"], "#");
    assert_eq!(c["grammars"][0]["format"], "monarch");
    assert!(c["grammars"][0]["data"]["tokenizer"]["root"].as_array().unwrap().len() > 5);
    assert_eq!(c["snippets"][0]["data"]["Table"]["prefix"], "table");
    assert_eq!(c["hasCode"], false);

    let zdir = temp_dir("ext-zip");
    let zip = zdir.join("wcp.ZIP");
    fs::write(&zip, zip_folder(&samples().join("word-count-plus"), "word-count-plus/")).unwrap();
    let wz = r.ok("ext:inspect", json!([zip.to_string_lossy()])).await;
    assert_eq!((wz["id"].as_str().unwrap(), wz["hasCode"].as_bool().unwrap()), ("textmason-samples.word-count-plus", true));
    r.ok("ext:install", json!([wz["token"]])).await;
    assert!(r.root().join("textmason-samples.word-count-plus-1.0.0/extension.js").is_file());
    assert_eq!(fs::read_dir(r.root().join(".staging")).unwrap().count(), 0, "staging cleaned");
    let listed = svc.list();
    let shape: Vec<(String, bool, String)> =
        listed.as_array().unwrap().iter().map(|x| (x["id"].as_str().unwrap().into(), x["enabled"].as_bool().unwrap(), x["state"].as_str().unwrap().into())).collect();
    assert_eq!(shape, [("textmason-samples.toml-language".into(), true, "inactive".into()), ("textmason-samples.word-count-plus".into(), true, "inactive".into())]);
    let prefs: Value = serde_json::from_str(&fs::read_to_string(r.root().join("extensions.json")).unwrap()).unwrap();
    assert!(prefs["extensions"]["textmason-samples.word-count-plus"]["installed"].as_str().unwrap().ends_with('Z'));
    let c = r.ok("ext:contributions", json!([])).await;
    assert_eq!(c["commands"][0]["id"], "wordCountPlus.count");
    assert_eq!(c["keybindings"][0]["key"], "Ctrl+K W");
    assert_eq!(c["menus"]["editor/context"][0]["command"], "wordCountPlus.count");
    assert_eq!(c["hasCode"], true);
    assert_eq!(svc.config()["wordCountPlus.completionMinLength"], 4);

    assert_eq!(r.ok("ext:activate", json!(["onStartup"])).await, json!(["textmason-samples.word-count-plus"]));
    assert_eq!(r.ok("ext:activate", json!(["onStartup"])).await, json!([]));
    until("active", || r.state_of("textmason-samples.word-count-plus") == "active").await;
    let uri = "file:///ws/notes.txt";
    r.ok("ext:docEvent", json!(["docOpen", { "uri": uri, "path": "/ws/notes.txt", "languageId": "plaintext", "version": 1, "text": "alpha beta gamma alpha" }])).await;
    r.ok("ext:docEvent", json!(["active", { "uri": uri, "selections": [] }])).await;
    until("status 4", || r.notes("status.update").iter().any(|p| p["text"] == "Words: 4" && p["visible"] == true)).await;
    r.ok("ext:docEvent", json!(["docChange", { "uri": uri, "version": 2, "text": "alpha beta gamma alpha delta" }])).await;
    r.ok("ext:docEvent", json!(["docSave", { "uri": uri }])).await;
    until("status 5", || r.notes("status.update").iter().any(|p| p["text"] == "Words: 5")).await;
    assert_eq!(r.ok("ext:executeCommand", json!(["wordCountPlus.count"])).await, 5);
    // the message request travels separately from the command's result and may land just after it
    until("message", || r.events().iter().any(|e| e["type"] == "request" && e["method"] == "message.show" && e["params"]["message"].as_str().is_some_and(|m| m.contains("5 words")))).await;
    until("provider", || r.notes("provider.register").iter().any(|p| p["kind"] == "completion")).await;
    let prov = r.notes("provider.register").into_iter().find(|p| p["kind"] == "completion").unwrap();
    assert_eq!(prov["languages"], json!(["plaintext", "markdown"]));
    let items = r.ok("ext:provide", json!([prov["handle"], { "kind": "completion", "uri": uri, "position": { "lineNumber": 1, "column": 1 } }])).await;
    let labels: Vec<&str> = items.as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["alpha", "beta", "gamma", "delta"]);
    assert!(items[0]["detail"].as_str().unwrap().contains("used 2 times"));
    assert_eq!(r.ok("ext:configChanged", json!([])).await, true);
    assert_eq!(r.ok("ext:docEvent", json!(["docClose", { "uri": uri }])).await, true);
    assert!(r.err("ext:docEvent", json!(["docBogus", {}])).await.contains("unknown document event"));

    r.ok("ext:setEnabled", json!(["textmason-samples.word-count-plus", false])).await;
    assert!(svc.host_pid().is_none());
    assert!(r.events().iter().any(|e| e["type"] == "hostReset"));
    let c = r.ok("ext:contributions", json!([])).await;
    assert_eq!(c["commands"].as_array().unwrap().len(), 0, "disabled extension contributes nothing");
    assert!(r.err("ext:executeCommand", json!(["wordCountPlus.count"])).await.contains("no running extension provides"));
    let prefs: Value = serde_json::from_str(&fs::read_to_string(r.root().join("extensions.json")).unwrap()).unwrap();
    assert_eq!(prefs["extensions"]["textmason-samples.word-count-plus"]["enabled"], false);
    r.ok("ext:setEnabled", json!(["textmason-samples.word-count-plus", true])).await;
    until("replayed onStartup", || svc.host_pid().is_some() && r.state_of("textmason-samples.word-count-plus") == "active").await;
    assert_eq!(r.ok("ext:executeCommand", json!(["wordCountPlus.count", "not-an-array"])).await, 0);

    let again = r.ok("ext:inspect", json!([samples().join("toml-language").to_string_lossy()])).await;
    assert_eq!(again["replaces"], "1.0.0");
    assert_eq!(r.ok("ext:discard", json!([again["token"]])).await, true);
    assert_eq!(r.ok("ext:discard", json!(["nope"])).await, true);
    r.ok("ext:uninstall", json!(["textmason-samples.toml-language"])).await;
    assert!(!r.root().join("textmason-samples.toml-language-1.0.0").exists());
    assert!(r.err("ext:uninstall", json!(["textmason-samples.toml-language"])).await.contains("not installed"));
    assert!(r.err("ext:setEnabled", json!(["nope.nope", true])).await.contains("not installed"));
    assert!(r.err("ext:install", json!(["bad-token"])).await.contains("nothing staged"));
    let list = r.ok("ext:reload", json!([])).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    svc.stop_host().await;
    let fresh = Service::new(r.root(), r.ctx.clone(), Hooks { emit: Box::new(|_| {}), ask: Box::new(|_, _, _| 1), settings: Box::new(|| json!({})), platform: "linux" });
    let fresh = Arc::new(fresh);
    assert_eq!(fresh.scan().await.unwrap()[0]["enabled"], true, "state persisted across restarts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_rejects_unsafe_or_invalid_packages_and_keeps_nothing_behind() {
    let r = Rig::new(None);
    let dir = temp_dir("ext-bad");
    let evil = dir.join("evil.zip");
    fs::write(&evil, make_zip(&[Z { name: "../escape.txt".into(), data: b"x".to_vec(), ..Default::default() }], false)).unwrap();
    assert!(r.err("ext:inspect", json!([evil.to_string_lossy()])).await.contains("path traversal"));
    let staging = r.root().join(".staging");
    assert_eq!(if staging.exists() { fs::read_dir(&staging).unwrap().count() } else { 0 }, 0);
    assert!(r.err("ext:inspect", json!([dir.join("missing").to_string_lossy()])).await.contains("not found"));
    fs::write(dir.join("a.txt"), "x").unwrap();
    assert!(r.err("ext:inspect", json!([dir.join("a.txt").to_string_lossy()])).await.contains("folder or a .zip"));
    #[cfg(unix)] // Windows has no such special files
    assert!(r.err("ext:inspect", json!(["/dev/null"])).await.contains("folder or a .zip"));
    let big = dir.join("big.zip");
    fs::File::create(&big).unwrap().set_len(101 * 1024 * 1024).unwrap();
    assert!(r.err("ext:inspect", json!([big.to_string_lossy()])).await.contains("larger than 100 MB"));
    let two = temp_dir("ext-two");
    fs::write(two.join("x.txt"), "x").unwrap();
    let nopkg = dir.join("nopkg.zip");
    fs::write(&nopkg, zip_folder(&two, "")).unwrap();
    assert!(r.err("ext:inspect", json!([nopkg.to_string_lossy()])).await.contains("no readable package.json"));
    let old = write_ext(&dir.join("old"), json!({ "name": "old", "engines": { "textmason": "^9.0.0" } }), &[]);
    assert!(r.err("ext:inspect", json!([old.to_string_lossy()])).await.contains("requires TextMason ^9.0.0"));
    let nomain = write_ext(&dir.join("nomain"), json!({ "name": "nomain", "main": "gone.js", "activationEvents": ["onStartup"] }), &[]);
    assert!(r.err("ext:inspect", json!([nomain.to_string_lossy()])).await.contains("main file not found: gone.js"));
    let linked = write_ext(&dir.join("linked"), json!({ "name": "linked" }), &[]);
    link_dir(&two, &linked.join("link"));
    assert!(r.install(&linked).await.unwrap_err().contains("symbolic links are not allowed"));
    assert!(!r.root().join("test.linked-1.0.0").exists());
    // broken installs are listed as invalid and cannot be enabled; duplicates and junk are reported
    write_ext(&r.root().join("test.broken-1.0.0"), json!({ "name": "broken", "engines": { "textmason": "^5.0.0" } }), &[]);
    fs::create_dir_all(r.root().join("junk")).unwrap();
    fs::write(r.root().join("stray.txt"), "").unwrap();
    write_ext(&r.root().join("test.dup-1.0.0"), json!({ "name": "dup" }), &[]);
    write_ext(&r.root().join("test.dup-2.0.0"), json!({ "name": "dup", "version": "2.0.0" }), &[]);
    write_ext(&r.root().join("weird"), json!({ "name": 5, "publisher": "x" }), &[]);
    let list = r.ok("ext:list", json!([])).await;
    let shape: Vec<(String, String, bool)> =
        list.as_array().unwrap().iter().map(|x| (x["id"].as_str().unwrap().into(), x["state"].as_str().unwrap().into(), x["enabled"].as_bool().unwrap())).collect();
    assert_eq!(shape, [("test.broken".to_string(), "invalid".to_string(), false), ("test.dup".into(), "inactive".into(), true), ("x.5".into(), "invalid".into(), false)]);
    assert!(r.err("ext:setEnabled", json!(["test.broken", true])).await.contains("cannot be enabled"));
    assert!(r.logs().contains("junk: cannot read package.json"));
    assert!(r.logs().contains("test.dup: ignoring test.dup-2.0.0, test.dup-1.0.0 is also installed"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_node_metadata_still_works_and_code_needs_a_clear_error() {
    let r = Rig::new(None);
    let src = temp_dir("ext-nonode");
    let code = write_ext(&src.join("code"), json!({ "name": "code", "main": "m.js", "activationEvents": ["onStartup"] }), &[("m.js", "exports.activate = () => {};")]);
    let decl = write_ext(&src.join("decl"), json!({ "name": "decl", "contributes": { "themes": [{ "id": "dusk", "path": "t.json" }] } }), &[("t.json", "{\"base\":\"vs\"}")]);
    r.install(&code).await.unwrap();
    r.install(&decl).await.unwrap();
    assert_eq!(r.ok("ext:list", json!([])).await.as_array().unwrap().len(), 2);
    let c = r.ok("ext:contributions", json!([])).await;
    assert_eq!((c["themes"][0]["id"].clone(), c["hasCode"].clone()), (json!("dusk"), json!(true)));
    let e = r.err("ext:activate", json!(["onStartup"])).await;
    assert!(e.starts_with("Node.js is required to run extensions"), "{e}");
    assert!(r.logs().contains("extension host failed to start: Node.js is required to run extensions"));
    assert!(r.err("ext:executeCommand", json!(["code.x"])).await.contains("no running extension provides code.x"));
    assert_eq!(r.ok("ext:provide", json!([1, { "kind": "hover" }])).await, Value::Null);
    assert_eq!(r.ok("ext:setWorkspace", json!([src.to_string_lossy()])).await, json!([]));
    r.ok("ext:setEnabled", json!(["test.code", false])).await;
    r.ok("ext:setEnabled", json!(["test.code", true])).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_node_is_refused_with_its_version() {
    let dir = temp_dir("ext-oldnode");
    let fake = dir.join(if cfg!(windows) { "node.cmd" } else { "node" });
    fs::write(&fake, if cfg!(windows) { "@echo v20.1.0\r\n" } else { "#!/bin/sh\necho v20.1.0\n" }).unwrap();
    make_executable(&fake);
    let r = Rig::new(Some(fake));
    let code = write_ext(&dir.join("code"), json!({ "name": "code", "main": "m.js", "activationEvents": ["onStartup"] }), &[("m.js", "")]);
    r.install(&code).await.unwrap();
    let e = r.err("ext:activate", json!(["onStartup"])).await;
    assert!(e.contains("Extensions need Node.js 22.15 or newer") && e.contains("v20.1.0"), "{e}");
    assert_eq!(r.err("ext:activate", json!(["onStartup"])).await, e, "the check is cached");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permissions_are_enforced_for_workspace_and_clipboard_and_workspace_contains_activates() {
    let (node, _gate) = need_node!();
    let r = Rig::new(Some(node));
    let svc = r.svc();
    let src = temp_dir("ext-perm");
    let ws = real_path(&temp_dir("ext-ws"));
    fs::write(ws.join("Cargo.toml"), "[package]").unwrap();
    fs::create_dir_all(ws.join("node_modules/x")).unwrap();
    fs::write(ws.join("node_modules/x/skip.zig"), "").unwrap();
    let code = |perm: &str| {
        format!(
            r#"exports.activate = (api) => {{ if (api.extension.id === 'test.reader') api.commands.registerCommand('writer.reserved', () => 1); return api.commands.registerCommand('{perm}.try', async (what, arg) => {{
    if (what === 'read') return api.workspace.fs.readFile(arg); if (what === 'write') {{ await api.workspace.fs.writeFile(arg, 'written'); return 'ok'; }}
    if (what === 'open') return (await api.workspace.openTextDocument(arg)).getText(); if (what === 'clip') {{ await api.env.clipboard.writeText('from ext'); return api.env.clipboard.readText(); }}
    if (what === 'edit') return api.editor.edit([]); if (what === 'pick') return [await api.window.showQuickPick(['a']), await api.window.showInputBox()];
    if (what === 'run') return api.commands.executeCommand('text.upper'); if (what === 'tool') return api.commands.executeCommand('tools.run1');
    if (what === 'status') {{ const a = api.window.createStatusBarItem(); a.command = 'tools.run1'; a.text = 'bad'; a.show(); const b = api.window.createStatusBarItem(); b.command = '{perm}.try'; b.text = 'good'; b.show(); return 'shown'; }}
    if (what === 'forge') {{ require('fs').writeSync(1, JSON.stringify({{ t: 'req', id: 99999, ext: 'nobody.nobody', method: 'fs.read', params: {{}} }}) + '\n'); console.log('printed by an extension'); return 'sent'; }}
  }}); }};"#
        )
    };
    r.install(&write_ext(&src.join("reader"), json!({ "name": "reader", "main": "main.js", "activationEvents": ["workspaceContains:**/*.toml", "workspaceContains:*.zig", "workspaceContains:{bad"], "permissions": ["workspace.read"] }), &[("main.js", &code("reader"))])).await.unwrap();
    r.install(&write_ext(&src.join("writer"), json!({ "name": "writer", "main": "main.js", "activationEvents": [], "permissions": ["workspace.read", "workspace.write", "clipboard"], "contributes": { "commands": [{ "id": "writer.try", "title": "Try" }, { "id": "writer.reserved", "title": "Reserved" }] } }), &[("main.js", &code("writer"))])).await.unwrap();
    assert_eq!(r.ok("ext:setWorkspace", json!([null])).await, json!([]));
    assert_eq!(r.ok("ext:setWorkspace", json!([ws.to_string_lossy()])).await, json!(["test.reader"]));
    until("reader active", || r.state_of("test.reader") == "active").await;
    let run = |args: Value| r.call("ext:executeCommand", args);
    assert_eq!(run(json!(["reader.try", ["read", "Cargo.toml"]])).await.unwrap(), "[package]");
    assert_eq!(run(json!(["reader.try", ["open", ws.join("Cargo.toml").to_string_lossy()]])).await.unwrap(), "[package]");
    assert!(run(json!(["reader.try", ["read", "../outside.txt"]])).await.unwrap_err().contains("outside the workspace folder"));
    assert!(run(json!(["reader.try", ["write", "x.txt"]])).await.unwrap_err().contains("needs the \"workspace.write\" permission"));
    assert!(run(json!(["reader.try", ["clip"]])).await.unwrap_err().contains("needs the \"clipboard\" permission"));
    assert_eq!(run(json!(["writer.try", ["write", "sub/new.txt"]])).await.unwrap(), "ok");
    assert_eq!(fs::read_to_string(ws.join("sub/new.txt")).unwrap(), "written");
    assert_eq!(run(json!(["writer.try", ["clip"]])).await.unwrap(), "from ext");
    assert_eq!(*r.clip.lock().unwrap(), "from ext");
    assert_eq!(run(json!(["writer.try", ["pick"]])).await.unwrap(), json!(["a", "typed"]));
    assert_eq!(run(json!(["writer.try", ["run"]])).await.unwrap(), "renderer ran text.upper");
    assert!(run(json!(["writer.try", ["tool"]])).await.unwrap_err().contains("executeCommand may run only the extension's own commands"));
    assert!(svc.handle_host_request("test.writer", "command.execute", &json!({ "command": "tools.run1" })).await.unwrap_err().contains("command tools.run1 is not allowed for extensions"));
    assert_eq!(run(json!(["writer.try", ["status"]])).await.unwrap(), "shown");
    let items: Vec<(Value, Value)> = r.notes("status.update").into_iter().filter(|p| p["visible"] == true).map(|p| (p["text"].clone(), p["command"].clone())).collect();
    assert_eq!(items, [(json!("bad"), Value::Null), (json!("good"), json!("writer.try"))]);
    assert!(r.logs().contains("status bar item: command tools.run1 is not allowed"));
    assert!(r.logs().contains("[test.reader] cannot register writer.reserved: it belongs to test.writer"));
    assert_eq!(run(json!(["writer.try", ["edit"]])).await.unwrap(), true);
    assert_eq!(run(json!(["writer.try", ["forge"]])).await.unwrap(), "sent");
    until("forged message ignored", || r.logs().contains("ignored a message to TextMason that did not come from the extension host itself (claimed extension: nobody.nobody)")).await;
    until("console output logged", || r.logs().contains("printed by an extension")).await;
    let outside = temp_dir("ext-outside");
    fs::write(outside.join("secret.txt"), "secret").unwrap();
    link_dir(&outside, &ws.join("out"));
    assert!(run(json!(["reader.try", ["read", "out/secret.txt"]])).await.unwrap_err().contains("outside the workspace folder (through a link)"));
    assert!(run(json!(["writer.try", ["write", "out/new/deeper.txt"]])).await.unwrap_err().contains("through a link"));
    if link_file(&outside.join("nothing-yet"), &ws.join("dangling")) {
        assert!(run(json!(["writer.try", ["write", "dangling"]])).await.unwrap_err().contains("cannot resolve"));
    }
    assert!(!outside.join("new").exists() && !outside.join("nothing-yet").exists());
    r.ok("ext:setWorkspace", json!([null])).await;
    assert!(run(json!(["writer.try", ["read", "Cargo.toml"]])).await.unwrap_err().contains("no workspace folder is open"));
    assert_eq!(r.ok("ext:respond", json!([424242, {}])).await, false);
    assert!(svc.handle_host_request("test.writer", "bogus", &json!({})).await.unwrap_err().contains("unknown request bogus"));
    assert!(svc.handle_host_request("nobody.nobody", "fs.read", &json!({})).await.unwrap_err().contains("unknown extension"));
    svc.stop_host().await;
}

fn sigkill(pid: u32) {
    let pid = pid.to_string();
    let (program, args) = if cfg!(windows) { ("taskkill", ["/F", "/PID"]) } else { ("kill", ["-s", "KILL"]) };
    assert!(std::process::Command::new(program).args(args).arg(pid).status().unwrap().success());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crashing_host_restarts_with_backoff_and_the_crasher_is_quarantined() {
    let (node, _gate) = need_node!();
    let no_edit: Answer = {
        let clip = Arc::new(Mutex::new(String::new()));
        let base = default_answer(clip);
        Arc::new(move |m, p| if m == "editor.edit" { None } else { base(m, p) })
    };
    let r = Rig::new(Some(node.clone())).with_answer(no_edit);
    let svc = r.svc();
    let src = temp_dir("ext-crash");
    r.install(&write_ext(&src.join("steady"), json!({ "name": "steady", "main": "main.js", "activationEvents": ["onStartup"], "permissions": ["workspace.write"], "contributes": { "commands": [{ "id": "steady.ping", "title": "Ping" }, { "id": "steady.edit", "title": "Edit" }] } }), &[("main.js", r#"
      exports.activate = (api) => { api.commands.registerCommand('steady.ping', () => 'pong'); api.commands.registerCommand('steady.edit', () => api.editor.edit([])); api.languages.registerHoverProvider('plaintext', { provideHover: () => new Promise(() => {}) }); };
      exports.deactivate = () => require('fs').writeFileSync(require('path').join(__dirname, 'deactivated'), 'yes');"#)])).await.unwrap();
    r.ok("ext:activate", json!(["onStartup"])).await;
    assert_eq!(r.ok("ext:executeCommand", json!(["steady.ping"])).await, "pong");
    until("hover provider", || r.notes("provider.register").iter().any(|p| p["kind"] == "hover")).await;
    let hover = r.notes("provider.register").into_iter().find(|p| p["kind"] == "hover").unwrap();
    let t0 = Instant::now();
    assert_eq!(r.ok("ext:provide", json!([hover["handle"], { "kind": "hover", "uri": "u", "position": { "lineNumber": 1, "column": 1 } }])).await, Value::Null);
    assert!(t0.elapsed() >= Duration::from_millis(1400));
    assert!(r.logs().contains(&format!("hover provider {}: timed out after 1500 ms", hover["handle"])));
    assert!(r.err("ext:executeCommand", json!(["steady.edit"])).await.contains("editor.edit timed out"));

    let first = svc.host_pid().unwrap();
    sigkill(first);
    until("hostReset", || r.events().iter().any(|e| e["type"] == "hostReset")).await;
    until("restart logged", || r.logs().contains("restarting extension host in 50 ms")).await;
    assert!(r.logs().contains(if cfg!(windows) { "[error] extension host exited unexpectedly (code 1)" } else { "[error] extension host exited unexpectedly (code null)" }));
    until("new host", || svc.host_pid().is_some_and(|p| p != first) && r.state_of("test.steady") == "active").await;
    assert_eq!(r.ok("ext:executeCommand", json!(["steady.ping"])).await, "pong", "other extensions keep working after a host crash");

    // crash during activation: that extension is quarantined, the others come back
    r.install(&write_ext(&src.join("bomb"), json!({ "name": "bomb", "main": "main.js", "activationEvents": ["onLanguage:bomb"] }), &[("main.js", "exports.activate = () => new Promise(() => {});")])).await.unwrap();
    r.ok("ext:activate", json!(["onStartup"])).await;
    until("steady back", || r.state_of("test.steady") == "active").await;
    let rr = Rig { host: r.host.clone(), ctx: r.ctx.clone(), clip: r.clip.clone() };
    let bombing = tokio::spawn(async move { rr.call("ext:activate", json!(["onLanguage:bomb"])).await });
    until("bomb activating", || r.state_of("test.bomb") == "activating").await;
    sigkill(svc.host_pid().unwrap());
    assert!(bombing.await.unwrap().is_err());
    until("bomb crashed", || r.state_of("test.bomb") == "crashed").await;
    // the state changes under the lock before the log line is emitted
    until("quarantine logged", || r.logs().contains("not restarting test.bomb until it is re-enabled")).await;
    assert!(r.events().iter().any(|e| e["type"] == "state" && e["id"] == "test.bomb" && e["state"] == "crashed"));
    until("steady active again", || svc.host_pid().is_some() && r.state_of("test.steady") == "active").await;
    assert_eq!(r.ok("ext:executeCommand", json!(["steady.ping"])).await, "pong");
    assert_eq!(r.ok("ext:activate", json!(["onLanguage:bomb"])).await, json!([]), "quarantined extension is not activated again");

    svc.stop_host().await;
    assert_eq!(fs::read_to_string(r.root().join("test.steady-1.0.0/deactivated")).unwrap(), "yes", "deactivate() runs on shutdown");
    svc.stop_host().await;
    assert_eq!(r.ok("ext:provide", json!([1, { "kind": "other" }])).await, Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_dies_while_starting_is_logged_and_restarted_with_growing_delay() {
    let (node, _gate) = need_node!();
    let r = Rig::with(Some(node), |c| {
        c.node_args = vec!["--eval".into(), "process.exit(3)".into()];
        c.max_restart_delay = Duration::from_millis(60);
    });
    let src = temp_dir("ext-dies");
    r.install(&write_ext(&src.join("c"), json!({ "name": "c", "main": "m.js", "activationEvents": ["onStartup"] }), &[("m.js", "")])).await.unwrap();
    assert!(r.err("ext:activate", json!(["onStartup"])).await.contains("extension host stopped"));
    until("failed to start", || r.logs().contains("extension host failed to start: extension host stopped")).await;
    until("exit code", || r.logs().contains("exited unexpectedly (code 3)")).await;
    until("capped backoff", || r.logs().contains("restarting extension host in 60 ms")).await;
    r.svc().stop_host().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_that_never_answers_times_out() {
    let (node, _gate) = need_node!();
    let r = Rig::with(Some(node), |c| {
        c.node_args = vec!["--eval".into(), "setInterval(() => {}, 1000)".into()];
        c.start_timeout = Duration::from_millis(400);
    });
    let src = temp_dir("ext-hang");
    r.install(&write_ext(&src.join("c"), json!({ "name": "c", "main": "m.js", "activationEvents": ["onStartup"] }), &[("m.js", "")])).await.unwrap();
    assert_eq!(r.err("ext:activate", json!(["onStartup"])).await, "timed out after 400 ms");
    assert!(r.svc().host_pid().is_none(), "the hung host was ended");
    assert!(!r.logs().contains("restarting"), "a host ended on purpose is not restarted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handlers_validate_arguments_and_udl_grammars_themes_and_conflicts() {
    let node = system_node();
    let r = Rig::new(node.clone());
    let src = temp_dir("ext-wire");
    let udl = json!({ "id": "kini2", "name": "Kini", "lineComment": ";", "keywords": { "keyword": ["section"] } });
    write_ext(&src.join("langs"), json!({ "name": "langs", "displayName": "A langs", "contributes": { "languages": [{ "id": "kini2", "extensions": [".kini2"] }], "grammars": [{ "language": "kini2", "format": "udl", "path": "g.json" }], "themes": [{ "id": "dusk", "path": "t.json" }, { "id": "gone", "path": "missing.json" }], "commands": [{ "id": "same.cmd", "title": "A" }], "settings": [{ "key": "x.size", "type": "number", "default": 1 }] } }), &[("g.json", &udl.to_string()), ("t.json", "{ \"base\": \"vs-dark\", \"rules\": [], }")]);
    write_ext(&src.join("other"), json!({ "name": "other", "main": "m.js", "activationEvents": ["onLanguage:kini2"], "contributes": { "commands": [{ "id": "same.cmd", "title": "B" }] } }), &[("m.js", "exports.activate = (api) => api.commands.registerCommand('other.lang', () => api.workspace.getConfiguration('x').get('size'));")]);
    assert_eq!(r.ok("ext:list", json!([])).await, json!([]));
    for name in ["langs", "other"] {
        r.install(&src.join(name)).await.unwrap();
    }
    let c = r.ok("ext:contributions", json!([])).await;
    assert_eq!((c["grammars"][0]["format"].clone(), c["grammars"][0]["data"]["id"].clone()), (json!("udl"), json!("kini2")));
    assert_eq!(c["themes"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect::<Vec<_>>(), [json!("dusk")]);
    assert_eq!((c["commands"].as_array().unwrap().len(), c["commands"][0]["extension"].clone()), (1, json!("test.langs")));
    assert!(r.logs().contains("command \"same.cmd\" is already provided by test.langs"));
    assert!(r.logs().contains("[test.langs] theme gone: cannot read missing.json"));
    assert_eq!(r.svc().config()["x.size"], 9, "user settings override extension defaults");
    if node.is_some() {
        assert_eq!(r.ok("ext:activate", json!(["onLanguage:kini2"])).await, json!(["test.other"]));
        assert_eq!(r.ok("ext:executeCommand", json!(["other.lang"])).await, 9);
    }
    assert_eq!(r.ok("ext:setWorkspace", json!([null])).await, json!([]));
    assert_eq!(r.ok("ext:docEvent", json!(["docOpen", { "uri": "u", "text": "" }])).await, true);
    for (ch, args, frag) in [
        ("ext:activate", json!(["workspaceContains:*"]), "invalid activation event"),
        ("ext:activate", json!(["bogus"]), "invalid activation event"),
        ("ext:inspect", json!([""]), "path must be a non-empty string"),
        ("ext:install", json!([5]), "token must be"),
        ("ext:discard", json!([]), "token must be"),
        ("ext:uninstall", json!([null]), "id must be"),
        ("ext:setEnabled", json!([{}, true]), "id must be"),
        ("ext:executeCommand", json!([""]), "command must be"),
        ("ext:provide", json!(["1", {}]), "handle must be an integer"),
        ("ext:provide", json!([1.5, {}]), "handle must be an integer"),
        ("ext:provide", json!([1, []]), "params must be an object"),
        ("ext:docEvent", json!(["docOpen", null]), "data must be an object"),
        ("ext:respond", json!(["x"]), "rid must be an integer"),
        ("ext:setWorkspace", json!([7]), "root must be"),
    ] {
        assert!(r.err(ch, args.clone()).await.contains(frag), "{ch} {args}");
    }
    assert!(handle_with(&r.host, &r.ctx, "files:read", &[]).await.is_none(), "other channels are not ours");
    assert!(handle_with(&r.host, &r.ctx, "ext:bogus", &[]).await.is_none());
    // UI answers: error, empty result, and an answer for a request nobody waits for
    let svc = r.svc();
    let s2 = svc.clone();
    let pending = tokio::spawn(async move { s2.ask_renderer("test.other", "custom.pick", json!({}), None).await });
    until("request emitted", || r.events().iter().any(|e| e["method"] == "custom.pick")).await;
    let rid = r.events().iter().find(|e| e["method"] == "custom.pick").unwrap()["rid"].clone();
    assert_eq!(r.ok("ext:respond", json!([rid, { "error": "user closed it" }])).await, true);
    assert_eq!(pending.await.unwrap().unwrap_err(), "user closed it");
    let s3 = svc.clone();
    let pending = tokio::spawn(async move { s3.ask_renderer("test.other", "custom.input", json!({}), None).await });
    until("second request", || r.events().iter().any(|e| e["method"] == "custom.input")).await;
    let rid = r.events().iter().find(|e| e["method"] == "custom.input").unwrap()["rid"].clone();
    assert_eq!(r.ok("ext:respond", json!([rid, null])).await, true);
    assert_eq!(pending.await.unwrap().unwrap(), Value::Null);
    assert_eq!(r.ok("ext:respond", json!([-1, {}])).await, false);
    r.ok("ext:setEnabled", json!(["test.other", false])).await;
    r.ok("ext:uninstall", json!(["test.other"])).await;
    r.ok("ext:reload", json!([])).await;
    assert_eq!(r.ok("ext:list", json!([])).await.as_array().unwrap().iter().map(|x| x["id"].clone()).collect::<Vec<_>>(), [json!("test.langs")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_uses_the_copy_staged_at_inspect_time_and_risky_permissions_need_confirmation() {
    let r = Rig::new(None);
    let src = temp_dir("ext-stage");
    let dir = write_ext(&src.join("net"), json!({ "name": "net", "permissions": ["network", "clipboard", "process.spawn"], "description": "original" }), &[("data.txt", "inspected")]);
    let info = r.ok("ext:inspect", json!([dir.to_string_lossy()])).await;
    fs::write(dir.join("data.txt"), "swapped after inspect").unwrap();
    write_ext(&dir, json!({ "name": "net", "permissions": [] }), &[]);
    r.host.mock.answer(&[1]);
    assert!(r.err("ext:install", json!([info["token"]])).await.contains("installation cancelled"));
    assert_eq!(r.ok("ext:list", json!([])).await, json!([]));
    assert_eq!(fs::read_dir(r.root().join(".staging")).unwrap().count(), 0);
    fs::write(dir.join("data.txt"), "inspected").unwrap();
    write_ext(&dir, json!({ "name": "net", "permissions": ["network"] }), &[]);
    let again = r.ok("ext:inspect", json!([dir.to_string_lossy()])).await;
    fs::write(dir.join("data.txt"), "swapped after inspect").unwrap();
    r.host.mock.answer(&[0]);
    r.ok("ext:install", json!([again["token"]])).await;
    assert_eq!(fs::read_to_string(r.root().join("test.net-1.0.0/data.txt")).unwrap(), "inspected", "the staged copy is installed, not the source as it is now");
    assert_eq!(r.svc().list()[0]["permissions"], json!([{ "id": "network", "description": "Connect to the network" }]));
    let quiet = write_ext(&src.join("quiet"), json!({ "name": "quiet", "permissions": ["clipboard"] }), &[]);
    r.host.mock.answer(&[1]);
    r.install(&quiet).await.expect("no native dialog without process.spawn or network");
    // reinstalling a new version replaces the old folder
    write_ext(&dir, json!({ "name": "net", "version": "1.1.0", "permissions": [] }), &[]);
    r.install(&dir).await.unwrap();
    assert!(!r.root().join("test.net-1.0.0").exists() && r.root().join("test.net-1.1.0").is_dir());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn zip_with_a_top_level_folder_or_at_the_root_and_corrupt_state_files() {
    let r = Rig::new(None);
    fs::write(r.root().join("extensions.json"), "not json").unwrap();
    let src = temp_dir("ext-ziproot");
    let pkg = write_ext(&src.join("flat"), json!({ "name": "flat" }), &[("README.md", "hi")]);
    let flat = src.join("flat.zip");
    fs::write(&flat, zip_folder(&pkg, "")).unwrap();
    let info = r.ok("ext:inspect", json!([flat.to_string_lossy()])).await;
    assert_eq!(info["id"], "test.flat");
    r.ok("ext:install", json!([info["token"]])).await;
    assert!(r.root().join("test.flat-1.0.0/README.md").is_file());
    let dirs = make_zip(&[Z { name: "pkg/".into(), ..Default::default() }, Z { name: "pkg/package.json".into(), data: br#"{"name":"nested","publisher":"test","version":"2.0.0","engines":{"textmason":"*"}}"#.to_vec(), ..Default::default() }], false);
    fs::write(src.join("nested.zip"), dirs).unwrap();
    let info = r.ok("ext:inspect", json!([src.join("nested.zip").to_string_lossy()])).await;
    assert_eq!(info["version"], "2.0.0");
    r.ok("ext:install", json!([info["token"]])).await;
    assert!(r.root().join("test.nested-2.0.0/package.json").is_file());
    let prefs: Value = serde_json::from_str(&fs::read_to_string(r.root().join("extensions.json")).unwrap()).unwrap();
    assert_eq!(prefs["extensions"].as_object().unwrap().len(), 2, "a corrupt state file starts over");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_stops_every_host_after_deactivating() {
    let Some(node) = system_node() else { return eprintln!("skipped: Node.js 22.15+ is not installed on this machine") };
    let _gate = GATE.write().await;
    let r = Rig::new(Some(node));
    let src = temp_dir("ext-shutdown");
    r.install(&write_ext(&src.join("s"), json!({ "name": "s", "main": "m.js", "activationEvents": ["onStartup"], "permissions": ["workspace.write"] }), &[("m.js", "exports.deactivate = () => require('fs').writeFileSync(require('path').join(__dirname, 'bye'), 'yes');")])).await.unwrap();
    assert_eq!(r.ok("ext:activate", json!(["onStartup"])).await, json!(["test.s"]));
    assert!(r.svc().host_pid().is_some());
    shutdown().await;
    assert!(r.svc().host_pid().is_none());
    assert!(r.root().join("test.s-1.0.0/bye").is_file());
    assert!(!r.logs().contains("restarting"));
}

#[path = "market_tests.rs"]
mod market_tests;

/// The Token Minimizer sample, every command, through the channels the app uses.
#[tokio::test(flavor = "multi_thread")]
async fn token_minimizer_runs_every_command() {
    let (node, _gate) = need_node!();
    const ID: &str = "textmason-samples.token-minimizer";
    const JS: &str = "// header comment\n/** jsdoc */\nfunction add(a, b) {\n    // eslint-disable-next-line no-console\n    console.log(\"http://x.y // not a comment\");   // trailing\n    return a + b;\n}\n";
    #[derive(Default)]
    struct Ui { clip: String, edits: Vec<Value>, executed: Vec<String>, pick: Option<&'static str>, undo: bool }
    let ui = Arc::new(Mutex::new(Ui::default()));
    let u = ui.clone();
    let answer: Answer = Arc::new(move |method, p| {
        let mut s = u.lock().unwrap();
        Some(Ok(match method {
            "message.show" if s.undo => if p["items"].as_array().is_some_and(|i| i.contains(&json!("Undo"))) { json!("Undo") } else { Value::Null },
            "message.show" => p["items"].get(0).cloned().unwrap_or(Value::Null),
            "quickPick" => s.pick.map_or(Value::Null, |w| json!(p["items"].as_array().unwrap().iter().position(|i| i["label"] == w).unwrap())),
            "editor.edit" => { s.edits.push(p.clone()); json!(true) }
            "command.execute" => { s.executed.push(p["command"].as_str().unwrap().into()); json!(true) }
            "clipboard.write" => { s.clip = p["text"].as_str().unwrap().into(); json!(true) }
            _ => return None,
        }))
    });
    let r = Rig::with(Some(node), |c| { c.app_version = env!("CARGO_PKG_VERSION").into(); c.renderer_timeout = Duration::from_secs(5); }).with_answer(answer);
    let clip = || ui.lock().unwrap().clip.clone();
    let shown = |t: &str| r.events().iter().any(|e| e["method"] == "message.show" && e["params"]["message"].as_str().is_some_and(|m| m.contains(t)));
    let run = |c: &'static str| { let r = &r; async move { r.ok("ext:executeCommand", json!([format!("tokenMinimizer.{c}")])).await } };
    let set = |v: Value| { let r = &r; async move { tm_files::handle(&r.host, "store:set", &[json!("settings"), v]).await.unwrap().unwrap(); } };

    let info = r.ok("ext:inspect", json!([samples().join("token-minimizer").to_string_lossy()])).await;
    assert_eq!((info["id"].as_str(), info["permissions"].as_array().unwrap().len(), info["permissions"][0]["id"].as_str()), (Some(ID), 1, Some("clipboard")));
    r.ok("ext:install", json!([info["token"]])).await;
    assert_eq!(r.ok("ext:activate", json!(["onStartup"])).await, json!([ID]));
    let c = r.ok("ext:contributions", json!([])).await;
    assert_eq!(c["menus"]["editor/context"].as_array().unwrap().len(), 3);
    assert!(c["keybindings"].as_array().unwrap().iter().any(|k| k["command"] == "tokenMinimizer.copy" && k["key"] == "Ctrl+Alt+M"));

    assert_eq!(run("copy").await, Value::Null, "no document open");
    until("asks for a file", || shown("open a file") || shown("Open a file")).await;

    let uri = "file:///ws/src/add.js";
    r.ok("ext:docEvent", json!(["docOpen", { "uri": uri, "path": "/ws/src/add.js", "languageId": "javascript", "version": 1, "text": JS }])).await;
    r.ok("ext:docEvent", json!(["active", { "uri": uri, "selections": [] }])).await;
    until("status bar", || r.notes("status.update").iter().any(|p| p["visible"] == true && p["text"].as_str().unwrap().starts_with("Tokens "))).await;
    let res = run("copy").await;
    let whole = clip();
    assert!(res["lang"] == "c" && res["after"].as_f64() < res["before"].as_f64(), "{res}");
    assert!(!whole.contains("header comment") && !whole.contains("jsdoc") && !whole.contains("trailing"));
    assert!(whole.contains("\"http://x.y // not a comment\"") && whole.contains("eslint-disable-next-line"));

    // one selection: only those lines, and Undo is offered
    let sel = json!([{ "startLineNumber": 3, "startColumn": 1, "endLineNumber": 7, "endColumn": 2 }]);
    r.ok("ext:docEvent", json!(["active", { "uri": uri, "selections": sel }])).await;
    run("copyMarkdown").await;
    assert!(clip().starts_with("add.js (lines 3-7)\n```javascript\nfunction add(a, b) {") && clip().ends_with("}\n```\n"), "{}", clip());
    ui.lock().unwrap().undo = true;
    run("replace").await;
    let e = ui.lock().unwrap().edits.last().unwrap()["edits"].clone();
    assert_eq!((e.as_array().unwrap().len(), &e[0]["range"]["startLineNumber"], &e[0]["range"]["endLineNumber"]), (1, &json!(3), &json!(7)));
    until("undo", || ui.lock().unwrap().executed.iter().any(|c| c == "edit.undo")).await;
    ui.lock().unwrap().undo = false;
    r.ok("ext:docEvent", json!(["active", { "uri": uri, "selections": [] }])).await;
    run("replace").await;
    let e = ui.lock().unwrap().edits.last().unwrap()["edits"][0].clone();
    assert_eq!((&e["range"], e["text"].as_str()), (&json!({ "startLineNumber": 1, "startColumn": 1, "endLineNumber": 8, "endColumn": 1 }), Some(whole.as_str())));

    ui.lock().unwrap().clip.clear();
    let stats = run("showStats").await;
    assert!(stats["steps"].as_array().unwrap().iter().any(|s| s["id"] == "com" && s["saved"].as_f64() > Some(0.0)));
    until("Copy Minimized button", || clip() == whole).await;

    ui.lock().unwrap().pick = Some("logs");
    assert_eq!(run("choosePreset").await, "logs");
    run("copy").await;
    assert!(clip().contains("// header comment"), "the logs preset keeps code comments");
    ui.lock().unwrap().pick = None;
    assert_eq!(run("choosePreset").await, Value::Null, "cancelled");
    ui.lock().unwrap().pick = Some("code");
    run("choosePreset").await;

    let log = "file:///ws/app.log";
    r.ok("ext:docEvent", json!(["docOpen", { "uri": log, "path": "/ws/app.log", "languageId": "plaintext", "version": 1, "text": "2026-12-18T10:00:00.000Z INFO started\n2026-12-18T10:00:01.000Z INFO started\n" }])).await;
    r.ok("ext:docEvent", json!(["active", { "uri": log, "selections": [] }])).await;
    run("copy").await;
    assert_eq!(clip(), "INFO started (×2)\n", ".log files use the logs preset");

    set(json!({ "tokenMinimizer.keepDirectives": false, "tokenMinimizer.includeFileName": false })).await;
    r.ok("ext:configChanged", json!([])).await;
    r.ok("ext:docEvent", json!(["active", { "uri": uri, "selections": [] }])).await;
    run("copy").await;
    assert!(!clip().contains("eslint-disable"), "keepDirectives is read");
    run("copyMarkdown").await;
    assert!(clip().starts_with("```javascript"), "includeFileName is read");
    set(json!({ "tokenMinimizer.statusBar": false })).await;
    r.ok("ext:configChanged", json!([])).await;
    r.ok("ext:docEvent", json!(["docChange", { "uri": uri, "version": 2, "text": "x\n" }])).await;
    until("status bar hidden", || r.notes("status.update").last().unwrap()["visible"] == false).await;
    assert!(!r.logs().to_lowercase().contains("error"), "{}", r.logs());
}
