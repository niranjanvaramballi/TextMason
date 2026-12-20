//! Channels that belong to the window and operating system rather than to a service crate: app info, dialogs,
//! clipboard, links, window state and the close handshake, the menu, and the preview origin.
use crate::{menu, TauriHost};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};
use tauri_plugin_opener::OpenerExt;
use tm_core::{ok, Args, Host, Res};

const ENCODINGS: &str = include_str!("../data/encodings.json");
const NOTICES: &str = include_str!("../../THIRD_PARTY_NOTICES.md");
/// If the UI never answers the close request (hung page), the window closes anyway after this long.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Shell {
    pub keymap: Mutex<HashMap<String, String>>,
    pub recent: Mutex<Vec<String>>,
    pub previews: Mutex<HashMap<String, PathBuf>>,
    pub closing: AtomicBool,
    pub close_seq: Mutex<u64>,
}

/// `file.txt:12:5` → path, line, column (same rule as the Electron app; a drive letter's colon is not a position).
pub fn parse_file_arg(arg: &str, cwd: &Path) -> Value {
    let (mut head, mut nums): (&str, Vec<u64>) = (arg, vec![]);
    while nums.len() < 2 {
        match head.rsplit_once(':') {
            Some((h, n)) if !h.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && !(h.len() == 1 && h.as_bytes()[0].is_ascii_alphabetic()) => {
                nums.insert(0, n.parse().unwrap_or(0));
                head = h;
            }
            _ => break,
        }
    }
    let p = Path::new(head);
    let full = if p.is_absolute() { p.to_path_buf() } else { cwd.join(p) };
    let mut o = json!({ "path": full.to_string_lossy() });
    if let Some(l) = nums.first() { o["line"] = json!(l); }
    if let Some(c) = nums.get(1) { o["column"] = json!(c); }
    o
}

pub fn argv_files(args: &[String], cwd: &Path) -> Vec<Value> {
    args.iter().filter(|a| !a.starts_with('-') && *a != ".").map(|a| parse_file_arg(a, cwd)).collect()
}

pub fn allowed_url(url: &str) -> bool {
    let u = url.trim_start().to_ascii_lowercase();
    u.starts_with("http://") || u.starts_with("https://") || u.starts_with("mailto:")
}

pub fn rebuild_menu(host: &TauriHost) {
    let app = &host.0;
    let sh = app.state::<Shell>();
    let keymap = sh.keymap.lock().map(|k| k.clone()).unwrap_or_default();
    let recent = sh.recent.lock().map(|r| r.clone()).unwrap_or_default();
    if let Ok(m) = menu::build(app, &recent, &keymap) {
        let _ = app.set_menu(m);
    }
}

/// Keeps the Open Recent submenu in step when the UI saves the 'recent' store.
pub fn note_store_write(host: &TauriHost, args: &[Value]) {
    if args.first().and_then(Value::as_str) != Some("recent") { return; }
    let files = args.get(1).and_then(|v| v.get("files")).and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    if let Ok(mut r) = host.0.state::<Shell>().recent.lock() { *r = files; }
    rebuild_menu(host);
}

macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => return Some(Err(e.to_string())) } }; }

pub async fn handle(host: &TauriHost, channel: &str, args: &[Value]) -> Option<Res> {
    let a = Args(args);
    let app = &host.0;
    Some(match channel {
        "app:info" => {
            let cwd = std::env::current_dir().unwrap_or_default();
            let argv: Vec<String> = std::env::args().skip(1).collect();
            let encodings: Value = serde_json::from_str(ENCODINGS).unwrap_or(Value::Null);
            let dark = app.get_webview_window("main").and_then(|w| w.theme().ok()) == Some(tauri::Theme::Dark);
            Ok(json!({
                "platform": host.platform(), "version": app.package_info().version.to_string(),
                "userData": host.user_data(), "versions": { "runtime": format!("Tauri {}", tauri::VERSION) },
                "argvFiles": argv_files(&argv, &cwd), "encodings": encodings,
                "home": app.path().home_dir().ok(), "dark": dark,
            }))
        }
        "app:notices" => ok(NOTICES),
        // Settings backup: the dialogs live here, the file work in tm-files (which takes the chosen path).
        "git:locate" if args.is_empty() => {
            let app = app.clone();
            let picked = tauri::async_runtime::spawn_blocking(move || {
                let d = app.dialog().file();
                #[cfg(windows)]
                let d = d.add_filter("Git", &["exe"]);
                d.blocking_pick_file().and_then(|p| p.into_path().ok())
            }).await.unwrap_or(None);
            match picked {
                Some(p) => tm_git::handle(host, "git:locate", &[json!(p.to_string_lossy())]).await.unwrap_or_else(|| Err("git:locate unavailable".into())),
                None => ok(Value::Null),
            }
        }
        "store:export" | "store:import" if args.is_empty() => {
            let (export, app, host) = (channel == "store:export", app.clone(), host.clone());
            let ch = channel.to_string();
            let path = tauri::async_runtime::spawn_blocking(move || {
                let d = app.dialog().file().add_filter("JSON", &["json"]);
                let p = if export { d.set_file_name("textmason-settings-backup.json").blocking_save_file() } else { d.blocking_pick_file() };
                p.and_then(|p| p.into_path().ok())
            }).await.unwrap_or(None);
            match path {
                Some(p) => tm_files::handle(&host, &ch, &[json!(p.to_string_lossy())]).await.unwrap_or_else(|| Err("store backup unavailable".into())),
                None => ok(false),
            }
        }
        "app:closeHold" => { bump_close_seq(app); ok(true) }
        "app:closeConfirmed" => { app.state::<Shell>().closing.store(true, Ordering::SeqCst); destroy_main(app); ok(true) }
        "dialog:open" => {
            let o = a.val(0);
            let (folder, start) = (o["folder"].as_bool() == Some(true), o["defaultPath"].as_str().map(PathBuf::from));
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let mut d = app.dialog().file();
                if let Some(s) = start { d = d.set_directory(s); }
                let picked: Vec<PathBuf> = if folder {
                    d.blocking_pick_folder().and_then(|p| p.into_path().ok()).into_iter().collect()
                } else {
                    d.blocking_pick_files().unwrap_or_default().into_iter().filter_map(|p| p.into_path().ok()).collect()
                };
                ok(picked)
            }).await.unwrap_or_else(|e| Err(e.to_string()))
        }
        "dialog:save" => {
            let start = a.val(0)["defaultPath"].as_str().map(PathBuf::from);
            let app = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let mut d = app.dialog().file();
                if let Some(s) = start {
                    if let Some(dir) = s.parent().filter(|p| p.is_dir()) { d = d.set_directory(dir); }
                    if let Some(name) = s.file_name() { d = d.set_file_name(name.to_string_lossy()); }
                }
                ok(d.blocking_save_file().and_then(|p| p.into_path().ok()))
            }).await.unwrap_or_else(|e| Err(e.to_string()))
        }
        "dialog:message" => {
            let o = a.val(0).clone();
            let host = host.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let buttons: Vec<String> = o["buttons"].as_array().map(|b| b.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                let buttons = if buttons.is_empty() { vec!["OK".to_string()] } else { buttons };
                let refs: Vec<&str> = buttons.iter().map(String::as_str).collect();
                let text = [o["message"].as_str().unwrap_or(""), o["detail"].as_str().unwrap_or("")].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n\n");
                ok(host.ask_with_kind("TextMason", &text, &refs, if o["type"] == "error" { MessageDialogKind::Error } else if o["type"] == "warning" { MessageDialogKind::Warning } else { MessageDialogKind::Info }))
            }).await.unwrap_or_else(|e| Err(e.to_string()))
        }
        "shell:openExternal" => {
            let url = tri!(a.str(0));
            if !allowed_url(url) { return Some(Err("blocked URL scheme".into())); }
            app.opener().open_url(url, None::<&str>).map(|_| json!(true)).map_err(|e| e.to_string())
        }
        "shell:showItem" => app.opener().reveal_item_in_dir(tri!(a.str(0))).map(|_| json!(true)).map_err(|e| e.to_string()),
        "clipboard:read" => ok(app.clipboard().read_text().unwrap_or_default()),
        "clipboard:write" => app.clipboard().write_text(a.val(0).as_str().map(String::from).unwrap_or_else(|| a.val(0).to_string())).map(|_| json!(true)).map_err(|e| e.to_string()),
        "preview:register" => {
            let dir = std::fs::canonicalize(tri!(a.str(0))).map_err(|e| e.to_string());
            match dir {
                Ok(d) => {
                    let token = new_token();
                    if let Ok(mut m) = app.state::<Shell>().previews.lock() { m.insert(token.clone(), d); }
                    ok(token)
                }
                Err(e) => Err(e),
            }
        }
        "win:setTitle" => { if let Some(w) = app.get_webview_window("main") { let _ = w.set_title(a.val(0).as_str().unwrap_or("TextMason")); } ok(true) }
        "win:fullscreen" => match app.get_webview_window("main") {
            Some(w) => { let on = !w.is_fullscreen().unwrap_or(false); w.set_fullscreen(on).map(|_| json!(on)).map_err(|e| e.to_string()) }
            None => ok(false),
        },
        "win:alwaysOnTop" => match app.get_webview_window("main") {
            Some(w) => { let on = !w.is_always_on_top().unwrap_or(false); w.set_always_on_top(on).map(|_| json!(on)).map_err(|e| e.to_string()) }
            None => ok(false),
        },
        "win:print" => print_html(app, tri!(a.str(0))).await.map(|_| json!(true)),
        "menu:setKeymap" => {
            let map: HashMap<String, String> = a.de::<Option<HashMap<String, String>>>(0).unwrap_or_default().unwrap_or_default();
            if let Ok(mut k) = app.state::<Shell>().keymap.lock() { *k = map; }
            rebuild_menu(host);
            ok(true)
        }
        _ => return None,
    })
}

fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    let mut h = RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    format!("{:010x}", h.finish() & 0xff_ffff_ffff)
}

fn bump_close_seq(app: &tauri::AppHandle) -> u64 {
    let sh = app.state::<Shell>();
    let mut s = sh.close_seq.lock().unwrap_or_else(|e| e.into_inner());
    *s += 1;
    *s
}

pub fn destroy_main(app: &tauri::AppHandle) {
    let app = app.clone();
    tm_term::kill_all();
    tm_lsp::kill_all();
    tm_remote::kill_all();
    tauri::async_runtime::block_on(async { tm_ext::shutdown().await; tm_git::dispose().await; });
    tm_dap::dispose();
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(w) = app.get_webview_window("main") { let _ = w.destroy(); }
        app.exit(0);
    });
}

/// The user asked to close: let the UI check for unsaved work first (`app:beforeClose`), but never hang on it.
pub fn request_close(app: &tauri::AppHandle) {
    let seq = bump_close_seq(app);
    let _ = app.emit("tm:event", json!({ "channel": "app:beforeClose", "payload": null }));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(CLOSE_GRACE).await;
        let still_waiting = *app.state::<Shell>().close_seq.lock().unwrap_or_else(|e| e.into_inner()) == seq;
        if still_waiting { app.state::<Shell>().closing.store(true, Ordering::SeqCst); destroy_main(&app); }
    });
}

async fn print_html(app: &tauri::AppHandle, html: &str) -> Result<(), String> {
    // A hidden window with scripts disabled loads the already-rendered HTML and prints it.
    let url = format!("data:text/html;charset=utf-8,{}", percent(html));
    let w = WebviewWindowBuilder::new(app, "print", WebviewUrl::External(url.parse().map_err(|e: url::ParseError| e.to_string())?))
        .visible(false).build().map_err(|e| e.to_string())?;
    tokio::time::sleep(Duration::from_millis(600)).await; // the page has no scripts; this only waits for layout
    let r = w.print().map_err(|e| e.to_string());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let _ = w.destroy();
    r
}

fn percent(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Message boxes with up to three custom buttons; the clicked button's index, or the last one when closed.
impl TauriHost {
    pub fn ask_with_kind(&self, title: &str, detail: &str, buttons: &[&str], kind: MessageDialogKind) -> usize {
        let d = self.0.dialog().message(detail).title(title).kind(kind);
        let last = buttons.len().saturating_sub(1);
        let idx = |r: MessageDialogResult| match r {
            MessageDialogResult::Custom(label) => buttons.iter().position(|b| *b == label).unwrap_or(last),
            MessageDialogResult::Yes | MessageDialogResult::Ok => 0,
            _ => last,
        };
        match buttons.len() {
            0 | 1 => { d.buttons(MessageDialogButtons::OkCustom(buttons.first().copied().unwrap_or("OK").to_string())).blocking_show(); 0 }
            2 => idx(MessageDialogResult::Custom(if d.buttons(MessageDialogButtons::OkCancelCustom(buttons[0].into(), buttons[1].into())).blocking_show() { buttons[0].into() } else { buttons[1].into() })),
            _ => idx(d.buttons(MessageDialogButtons::YesNoCancelCustom(buttons[0].into(), buttons[1].into(), buttons[2].into())).blocking_show_with_result()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_arguments_carry_line_and_column_and_keep_drive_letters() {
        let cwd = Path::new("/work");
        let at = |rel: &str| cwd.join(rel).to_string_lossy().into_owned(); // "\\" between the parts on Windows
        assert_eq!(parse_file_arg("a.rs:12:5", cwd), json!({"path": at("a.rs"), "line": 12, "column": 5}));
        assert_eq!(parse_file_arg("a.rs:12", cwd), json!({"path": at("a.rs"), "line": 12}));
        assert_eq!(parse_file_arg("notes:todo", cwd)["path"], at("notes:todo"));
        assert_eq!(parse_file_arg("x:1:2:3", cwd), json!({"path": at("x:1"), "line": 2, "column": 3}));
        #[cfg(not(windows))]
        {
            assert_eq!(parse_file_arg("/abs/b.txt", cwd), json!({"path": "/abs/b.txt"}));
            assert_eq!(parse_file_arg("C:", cwd)["path"], "/work/C:");
        }
        #[cfg(windows)]
        assert_eq!(parse_file_arg(r"C:\abs\b.txt:3", cwd), json!({"path": r"C:\abs\b.txt", "line": 3}));
    }

    #[test]
    fn flags_and_dot_are_not_files() {
        let cwd = Path::new("/w");
        let v = argv_files(&["--new-window".into(), ".".into(), "f.txt".into()], cwd);
        assert_eq!(v, vec![json!({"path": cwd.join("f.txt").to_string_lossy()})]);
    }

    #[test]
    fn only_web_and_mail_links_open() {
        assert!(allowed_url("https://example.com") && allowed_url("HTTP://x") && allowed_url("mailto:a@b.c") && allowed_url("  https://x"));
        assert!(!allowed_url("file:///etc/passwd") && !allowed_url("javascript:alert(1)") && !allowed_url("ms-msdt:x") && !allowed_url(""));
    }

    #[test]
    fn percent_encoding_is_reversible_for_html() {
        assert_eq!(percent("<a b>é"), "%3Ca%20b%3E%C3%A9");
        assert_eq!(new_token().len(), 10);
        assert_ne!(new_token(), new_token());
    }
}
