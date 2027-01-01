//! What the acceptance tests (tests/uat_*.rs) share: a workbench with the real services behind it that is used through
//! keys, clicks and the command palette, and the fixture files the steps work on.
#![allow(dead_code)] // every test file uses its own part of this
use futures::FutureExt;
use gpui::{point, px, Entity, Focusable, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use textmason_native::form::Input;
use textmason_native::host::NativeHost;
use textmason_native::services::Services;
use textmason_native::ui::{actions, workbench::Workbench};
use tm_core::Host;

/// The app's own program, which Git runs to ask for passwords and to edit a rebase plan.
pub const APP: &str = env!("CARGO_BIN_EXE_textmason-native");

/// Answers every native question with its first button and remembers it.
#[derive(Clone)]
struct AskingHost {
    inner: NativeHost,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Host for AskingHost {
    fn emit(&self, channel: &str, payload: Value) {
        self.inner.emit(channel, payload)
    }
    fn user_data(&self) -> PathBuf {
        self.inner.user_data()
    }
    fn ask(&self, title: &str, _: &str, _: &[&str]) -> usize {
        self.asked.lock().unwrap().push(title.into());
        0
    }
}

pub struct App<'a> {
    pub wb: Entity<Workbench>,
    pub cx: &'a mut VisualTestContext,
    /// Everything this test writes is below this folder, the settings in `ud`.
    pub dir: PathBuf,
    pub services: Services,
    pub asked: Arc<Mutex<Vec<String>>>,
}

/// A temporary folder by its real name: macOS links /var, Windows shortens long names.
pub fn temp(name: &str) -> PathBuf {
    let dir = std::fs::canonicalize(tm_core::testing::temp_dir(name)).unwrap();
    PathBuf::from(tm_trust::strip_verbatim(&dir.to_string_lossy()))
}

pub fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// Whether a tool these tests need is there. With TEXTMASON_REQUIRE_TOOLS=1 a missing one is a failure.
pub fn available(what: &str, found: bool) -> bool {
    if !found {
        assert!(std::env::var("TEXTMASON_REQUIRE_TOOLS").as_deref() != Ok("1"), "{what} is not installed, and TEXTMASON_REQUIRE_TOOLS=1 asks for it");
        // not with eprintln!: the test runner hides that for tests that pass
        let _ = writeln!(std::io::stderr(), "SKIPPED: {what} is not installed");
    }
    found
}

/// No Git configuration of the user or the system, a fixed identity.
pub fn git_environment() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let home = temp("uat-git-home");
        let config = home.join(".gitconfig");
        write(&config, "[init]\n\tdefaultBranch = main\n[user]\n\tname = Tess\n\temail = t@t\n[commit]\n\tgpgsign = false\n[core]\n\tautocrlf = false\n[protocol \"file\"]\n\tallow = always\n[credential]\n\thelper =\n");
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        std::env::set_var("GIT_CONFIG_GLOBAL", config);
    });
}

pub fn git_installed() -> bool {
    available("Git", Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success()))
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git").args(args).current_dir(dir).output().unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

pub fn start<'a>(cx: &'a mut TestAppContext, name: &str) -> App<'a> {
    start_with(cx, name, json!({}))
}

/// The workbench in a test window. A language server that happens to be installed takes part only when `settings` say so.
pub fn start_with<'a>(cx: &'a mut TestAppContext, name: &str, settings: Value) -> App<'a> {
    git_environment();
    let dir = temp(name);
    // nothing in a test reaches the network
    let mut all = json!({ "lsp.enabled": false, "files.eol": "LF", "extensions.marketplaceUrl": "https://127.0.0.1:1/index.json" });
    for (k, v) in settings.as_object().unwrap() {
        all[k] = v.clone();
    }
    write(&dir.join("ud").join("User").join("settings.json"), all.to_string());
    start_in(cx, dir)
}

/// The workbench on a folder that may hold the settings and the session of an earlier start.
pub fn start_in(cx: &mut TestAppContext, dir: PathBuf) -> App<'_> {
    cx.executor().allow_parking();
    // as main does: CI starts its steps with Ctrl+C disabled
    #[cfg(windows)]
    textmason_native::startup::enable_ctrl_c_for_children();
    let (host, events) = NativeHost::with_user_data(dir.join("ud"));
    // the steps are about what a trusted folder can do; the question itself has its tests in tm-trust
    assert!(tm_trust::for_host(&host).request(&dir, "test", |_, _| true));
    let asked: Arc<Mutex<Vec<String>>> = Default::default();
    let git = Arc::new(tm_git::Git::new(vec![APP.to_string()]));
    // keys of AI and Remote stay in memory: the credential store of the computer is not touched
    let ai = tm_ai::Service::new("http://127.0.0.1:9", Arc::new(tm_ai::secrets::MemoryStore::default()), true);
    let mut remote = tm_remote::Ctx::system();
    remote.persistent = Arc::new(tm_remote::secrets::MemoryStore::default());
    remote.home = None;
    remote.engines.clear();
    let (remote, questions) = (Arc::new(remote), asked.clone());
    let services = Services::new(host).unwrap().with_interceptor(Arc::new(move |inner, channel, args| {
        let (git, ai, remote) = (git.clone(), ai.clone(), remote.clone());
        let host = AskingHost { inner, asked: questions.clone() };
        async move {
            match channel.split(':').next() {
                Some("git") => tm_git::handle_with(&git, &host, &channel, &args).await,
                Some("ai") => ai.handle(&host, &channel, &args).await,
                Some("remote") => tm_remote::handle_with(&host, &remote, &channel, &args).await,
                Some("ext") => tm_ext::handle(&host, &channel, &args).await,
                _ => None,
            }
        }
        .boxed()
    }));
    cx.update(|cx| {
        let keys = actions::key_bindings(false, cx);
        cx.bind_keys(keys);
    });
    let svc = services.clone();
    let (wb, cx) = cx.add_window_view(|_, cx| Workbench::new(svc, events, cx));
    cx.simulate_resize(gpui::size(px(1400.), px(900.)));
    cx.update(|window, cx| window.focus(&wb.focus_handle(cx), cx));
    wb.update(cx, |w, cx| {
        // as the app itself starts
        w.start(vec![], cx);
        w.start_extensions(cx);
    });
    cx.run_until_parked();
    App { wb, cx, dir, services, asked }
}

impl App<'_> {
    // ---- looking

    pub fn read<R>(&mut self, f: impl FnOnce(&Workbench, &gpui::App) -> R) -> R {
        self.wb.read_with(self.cx, f)
    }

    /// Poll until `ok`: services answer on their own threads, timers of the app run on the test clock.
    #[track_caller]
    pub fn until(&mut self, what: &str, mut ok: impl FnMut(&mut Self) -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while std::time::Instant::now() < end {
            self.cx.run_until_parked();
            if ok(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
            self.cx.executor().advance_clock(Duration::from_millis(50));
        }
        let seen = self.situation();
        panic!("{what}: not reached\n{seen}");
    }

    #[track_caller]
    pub fn wait(&mut self, what: &str, ok: impl Fn(&Workbench, &gpui::App) -> bool) {
        self.until(what, |a| a.read(&ok));
    }

    /// What is on the screen, for the message of a failed step.
    pub fn situation(&mut self) -> String {
        let prompt = self.cx.pending_prompt();
        self.read(|w, cx| {
            let doc = w.state.doc().map(|d| (d.doc.title(), d.doc.model.text().chars().take(400).collect::<String>()));
            let screen = w.terminal.read(cx).panel.active_tab().map(|t| t.term.all_text());
            format!(
                "status {:?}\ndocument {doc:?}\nfocus {:?}\ndialog {:?}\nlist {:?}\nnative question {prompt:?}\npane {:?}\nresults {:?}\nSource Control {:?}\nterminal {screen:?}",
                w.state.status,
                w.state.focus,
                w.features.dialog.read(cx).form().map(|f| f.title.clone()),
                w.tools.pick.read(cx).labels().into_iter().take(10).collect::<Vec<_>>(),
                w.pane_in_front().map(|p| p.title.clone()),
                w.tools.results.title,
                w.scm.read(cx).model.error,
            )
        })
    }

    pub fn text(&mut self) -> String {
        self.read(|w, _| w.state.doc().map(|d| d.doc.model.text()).unwrap_or_default())
    }

    /// (line, column) of the caret, from 1 as in the status bar.
    pub fn caret(&mut self) -> (usize, usize) {
        self.read(|w, _| {
            let m = &w.state.doc().expect("a document is open").doc.model;
            let (l, c) = m.line_col(m.primary().head);
            (l + 1, c + 1)
        })
    }

    pub fn title(&mut self) -> String {
        self.read(|w, _| w.state.doc().map(|d| d.doc.title()).unwrap_or_default())
    }

    pub fn status(&mut self) -> String {
        self.read(|w, _| w.state.status.clone().map(|s| s.0).unwrap_or_default())
    }

    #[track_caller]
    pub fn said(&mut self, text: &str) {
        self.until(text, |a| a.status().contains(text));
    }

    pub fn front<V: gpui::Render>(&mut self) -> Option<Entity<V>> {
        self.read(|w, _| w.front::<V>())
    }

    #[track_caller]
    pub fn pane<V: gpui::Render>(&mut self, what: &str) -> Entity<V> {
        self.until(what, |a| a.front::<V>().is_some());
        self.cx.run_until_parked();
        self.front::<V>().unwrap()
    }

    pub fn store(&mut self, name: &str) -> Value {
        self.services.call_blocking("store:get", vec![json!(name)]).unwrap()
    }

    // ---- the keyboard

    pub fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    /// Type text. A suggestion that is on offer is dismissed before Enter, so that Enter always starts a new line.
    pub fn type_(&mut self, text: &str) {
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                if self.read(|w, _| w.lsp.completion.is_some()) {
                    self.cx.simulate_keystrokes("escape");
                }
                self.cx.simulate_keystrokes("enter");
            }
            if !line.is_empty() {
                self.cx.simulate_input(line);
            }
        }
        self.cx.run_until_parked();
    }

    /// Ctrl+N and this text.
    pub fn new_doc(&mut self, text: &str) {
        self.keys("ctrl-n");
        self.type_(text);
    }

    /// Run a command from the command palette: Ctrl+Shift+P, its title, Enter.
    #[track_caller]
    pub fn palette(&mut self, title: &str) {
        self.keys("ctrl-shift-p");
        self.cx.simulate_input(title);
        self.cx.run_until_parked();
        let first = self.read(|w, _| w.state.palette.items.first().map(|i| w.state.command_title(*i).to_string()));
        assert_eq!(first.as_deref(), Some(title), "the command palette's first entry");
        self.keys("enter");
    }

    /// Wait for the list to choose from, type until the wanted entry is first, Enter.
    #[track_caller]
    pub fn choose(&mut self, label: &str) {
        self.wait(label, |w, cx| w.tools.pick.read(cx).labels().iter().any(|l| l.contains(label)));
        self.cx.run_until_parked();
        self.cx.simulate_input(label);
        self.wait(label, |w, cx| w.tools.pick.read(cx).labels().first().is_some_and(|l| l.contains(label)));
        self.keys("enter");
    }

    /// Fill in the dialog with this title from the keyboard and accept or cancel it.
    #[track_caller]
    pub fn dialog(&mut self, title: &str, fields: &[(&str, &str)], accept: bool) {
        self.wait(title, |w, cx| w.features.dialog.read(cx).form().is_some_and(|f| f.title.contains(title)));
        self.cx.run_until_parked();
        let form = self.read(|w, cx| w.features.dialog.read(cx).form().unwrap().clone());
        let is_text = |i: usize| matches!(form.fields[i].input, Input::Text | Input::Area | Input::Secret);
        let mut at = (0..form.fields.len()).find(|i| is_text(*i)).unwrap_or(0);
        for (id, value) in fields {
            let to = form.fields.iter().position(|f| f.id == *id).unwrap_or_else(|| panic!("{title} has no field {id}"));
            while at != to {
                self.keys("tab");
                at = (at + 1) % form.fields.len();
            }
            if is_text(to) {
                self.keys("end shift-home delete");
                for (i, line) in value.split('\n').enumerate() {
                    if i > 0 {
                        self.keys("shift-enter");
                    }
                    self.cx.simulate_input(line);
                }
                continue;
            }
            for _ in 0..40 {
                let now = self.read(|w, cx| w.features.dialog.read(cx).form().unwrap().fields[to].value.clone());
                if now == *value {
                    break;
                }
                self.keys(if form.fields[to].input == Input::Check { "space" } else { "down" });
            }
            let now = self.read(|w, cx| w.features.dialog.read(cx).form().unwrap().fields[to].value.clone());
            assert_eq!(now, *value, "{title}: {id}");
        }
        self.keys(if accept { "enter" } else { "escape" });
    }

    /// Answer a question of the operating system's dialog.
    #[track_caller]
    pub fn answer(&mut self, question: &str, button: &str) {
        self.until(question, |a| a.cx.pending_prompt().is_some_and(|p| p.0.contains(question)));
        self.cx.simulate_prompt_answer(button);
        self.cx.run_until_parked();
    }

    /// Choose files or a folder in the system's open dialog.
    #[track_caller]
    pub fn choose_paths(&mut self, paths: &[&Path]) {
        self.until("file dialog", |a| a.cx.did_prompt_for_paths());
        let paths = paths.iter().map(|p| p.to_path_buf()).collect();
        self.cx.simulate_path_prompt_response(move |_| Some(paths));
        self.cx.run_until_parked();
    }

    /// Choose a name in the system's save dialog.
    #[track_caller]
    pub fn choose_new(&mut self, path: &Path) {
        self.until("save dialog", |a| a.cx.did_prompt_for_new_path());
        let path = path.to_path_buf();
        self.cx.simulate_new_path_selection(move |_| Some(path));
        self.cx.run_until_parked();
    }

    // ---- the mouse

    #[track_caller]
    pub fn spot(&mut self, selector: &str) -> Point<Pixels> {
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        self.until(selector, |a| a.cx.debug_bounds(selector).is_some());
        self.cx.debug_bounds(selector).unwrap().center()
    }

    #[track_caller]
    pub fn click(&mut self, selector: &str) {
        let at = self.spot(selector);
        self.click_at(at, Modifiers::default());
    }

    #[track_caller]
    pub fn right_click(&mut self, selector: &str) {
        let at = self.spot(selector);
        self.cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.cx.run_until_parked();
    }

    pub fn click_at(&mut self, at: Point<Pixels>, modifiers: Modifiers) {
        self.cx.simulate_mouse_move(at, None, modifiers);
        self.cx.simulate_click(at, modifiers);
        self.cx.run_until_parked();
    }

    pub fn ctrl(&mut self) -> Modifiers {
        self.cx.update(|_, cx| Modifiers::secondary_key(cx))
    }

    /// Where a character of the text is on screen, `at` characters into the `nth` occurrence of `word`.
    #[track_caller]
    pub fn word(&mut self, word: &str, nth: usize, at: usize) -> Point<Pixels> {
        let text = self.text();
        let byte = text.match_indices(word).nth(nth).unwrap_or_else(|| panic!("{word:?} is not in the text")).0 + at;
        let line = text[..byte].matches('\n').count();
        let col = text[text[..byte].rfind('\n').map_or(0, |i| i + 1)..byte].chars().count();
        self.cx.run_until_parked();
        self.read(|w, _| {
            let l = w.layout.as_ref().expect("the editor is on screen");
            let b = l.caret_bounds(line, col).unwrap_or_else(|| panic!("{word:?} is on screen"));
            point(b.left() + px(2.), b.center().y)
        })
    }

    /// Put the caret into the text with a click.
    #[track_caller]
    pub fn click_word(&mut self, word: &str, at: usize) {
        let p = self.word(word, 0, at);
        self.click_at(p, Modifiers::default());
    }

    // ---- files

    /// Open a folder from the File menu's command and the system's dialog.
    #[track_caller]
    pub fn open_folder(&mut self, dir: &Path) {
        self.keys("ctrl-k ctrl-o");
        self.choose_paths(&[dir]);
        let want = dir.to_string_lossy().into_owned();
        self.wait("folder open", |w, _| w.state.explorer.root.as_deref() == Some(want.as_str()));
    }

    /// Open a file with Ctrl+O and the system's dialog. It can also open as a hex or large file view.
    #[track_caller]
    pub fn open(&mut self, path: &Path) {
        self.keys("ctrl-o");
        self.choose_paths(&[path]);
    }

    #[track_caller]
    pub fn open_text(&mut self, path: &Path) {
        self.open(path);
        self.wait(&format!("{} open", path.display()), |w, _| w.pane_in_front().is_none() && w.state.doc().is_some_and(|d| d.doc.path.as_deref() == Some(path)));
        self.cx.run_until_parked();
    }

    /// Wait until the file service watches this open file: its first look at the file is what changes are measured by.
    pub fn watched(&mut self, path: &Path) {
        self.services.call_blocking("fs:watch", vec![json!([path.to_string_lossy()])]).unwrap();
    }

    #[track_caller]
    pub fn save(&mut self) {
        self.keys("ctrl-s");
        self.wait("saved", |w, _| w.state.doc().is_some_and(|d| !d.doc.is_dirty()));
    }

    /// Close every tab, without keeping what was typed.
    #[track_caller]
    pub fn close_all(&mut self) {
        self.keys("ctrl-k ctrl-w");
        self.until("everything closed", |a| {
            if a.cx.has_pending_prompt() {
                a.cx.simulate_prompt_answer("Don't Save");
            } else if a.read(|w, cx| w.features.dialog.read(cx).is_open()) {
                a.keys("enter");
            }
            a.read(|w, _| w.state.docs.is_empty() && w.tools.panes.open.is_empty())
        });
    }

    /// Files below the test's folder that contain `needle`.
    pub fn files_with(&self, needle: &str) -> Vec<PathBuf> {
        files_with(&self.dir, needle)
    }
}

pub fn files_with(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = vec![];
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                dirs.push(p);
            } else if std::fs::read(&p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes())) {
                found.push(p);
            }
        }
    }
    found
}

// ---- fixtures

pub const CONTROLLER: &str = "src/main/java/com/acme/web/OrderController.java";
pub const SERVICE: &str = "src/main/java/com/acme/order/OrderService.java";
pub const REPOSITORY: &str = "src/main/java/com/acme/order/OrderRepository.java";
pub const UTIL: &str = "src/main/java/com/acme/util/Util.java";

/// A path in the fixture folder, with the separators of this system.
pub fn at(root: &Path, relative: &str) -> PathBuf {
    relative.split('/').fold(root.to_path_buf(), |p, part| p.join(part))
}

/// The project the steps work on: Java in the layout of Maven, files in several encodings, and bytes.
pub fn fixture(dir: &Path) -> PathBuf {
    let root = dir.join("fx");
    let w = |rel: &str, bytes: &[u8]| write(&at(&root, rel), bytes);
    w(CONTROLLER, b"package com.acme.web;\n\nimport com.acme.order.OrderService;\nimport com.acme.model.Order;\n\npublic class OrderController {\n    private final OrderService service = new OrderService(null);\n\n    public Order create(String name) {\n        return service.place(name);\n    }\n}\n");
    w(SERVICE, b"package com.acme.order;\n\nimport com.acme.model.Order;\nimport com.acme.util.Util;\n\npublic class OrderService {\n    private final OrderRepository repo;\n\n    public OrderService(OrderRepository repo) { this.repo = repo; }\n\n    public Order place(String name) {\n        Order o = new Order(name);\n        Util.log(\"placing\");\n        repo.save(o);\n        return o;\n    }\n}\n");
    w(REPOSITORY, b"package com.acme.order;\n\nimport com.acme.model.Order;\n\npublic interface OrderRepository {\n    void save(Order order);\n}\n");
    w("src/main/java/com/acme/model/Order.java", b"package com.acme.model;\n\npublic class Order {\n    private final String name;\n    public Order(String name) { this.name = name; }\n}\n");
    w(UTIL, b"package com.acme.util;\n\npublic final class Util {\n    public static void log(String s) { System.out.println(s); }\n}\n");
    w("README.md", b"# TextMason fixture\n\nSome **bold** text.\n\n- one\n- two\n");
    let utf16: Vec<u8> = [0xff, 0xfe].into_iter().chain("Hello UTF-16 ✓\r\nSecond line\r\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    w("utf16.txt", &utf16);
    w("latin.txt", b"caf\xe9 cr\xe8me\r\n");
    w("data.bin", &(0..4096u32).map(|i| i as u8).collect::<Vec<_>>());
    w("sample.kini", b"section main\n  name = \"x\" ; comment\n  size = 0x1Fk\nend\n");
    w("tool.js", b"const path = require('path');\nconsole.log(path.basename(__filename) + ':2:1: error: example');\n");
    root
}

/// The line of [`big_log`] that the searches look for.
pub const NEEDLE_LINE: u64 = 250_000;

/// A log of 40 MB, over the limit of the text editor.
pub fn big_log(path: &Path) {
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let (mut size, mut line) = (0, 0);
    while size < 40 * 1024 * 1024 {
        line += 1;
        let s = format!("2026-12-09T03:{:02}:00 INFO request id={line} path=/api/orders status=200 {}\n", line % 60, if line == NEEDLE_LINE { "ERROR needle" } else { "" });
        out.write_all(s.as_bytes()).unwrap();
        size += s.len();
    }
    out.flush().unwrap();
}
