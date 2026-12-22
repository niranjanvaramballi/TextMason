mod dispatch;
mod menu;
mod migrate;
mod shell;
#[cfg(feature = "uat")]
mod uat;
mod winstate;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use tauri::http::{header, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tm_core::Host;

/// The running application as the service crates see it.
#[derive(Clone)]
pub struct TauriHost(pub AppHandle);

impl Host for TauriHost {
    fn emit(&self, channel: &str, payload: Value) {
        let _ = self.0.emit("tm:event", json!({ "channel": channel, "payload": payload }));
    }
    fn user_data(&self) -> PathBuf {
        let d = test_user_data()
            .or_else(|| portable_dir().map(Path::to_path_buf))
            .unwrap_or_else(|| self.0.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("TextMason")));
        let _ = std::fs::create_dir_all(&d);
        d
    }
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize {
        #[cfg(feature = "uat")]
        if let Some(i) = uat::answer(buttons.len()) { return i; }
        self.ask_with_kind(title, detail, buttons, tauri_plugin_dialog::MessageDialogKind::Info)
    }
}

/// Marker files that make a copy portable when they sit next to the executable.
const PORTABLE_MARKERS: [&str; 2] = ["portable", "TextMason.portable"];

/// The portable version keeps every setting in a `data` folder beside the executable (a USB stick, a folder without an
/// installer) instead of the per-user app data folder. Pure so it can be tested for any layout.
pub fn portable_data_dir(exe: &Path, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let dir = exe.parent()?;
    PORTABLE_MARKERS.iter().any(|m| is_file(&dir.join(m))).then(|| dir.join("data"))
}

fn portable_dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| std::env::current_exe().ok().and_then(|exe| portable_data_dir(&exe, Path::is_file))).as_deref()
}

/// Whether this binary can run the UI acceptance suite at all. Only builds with the `uat` feature can; a release build
/// ignores TEXTMASON_UAT and the other test variables whatever the environment says.
#[cfg(feature = "uat")]
pub fn test_hooks_enabled(env: &std::collections::HashMap<String, String>) -> bool {
    env.get("TEXTMASON_UAT").is_some_and(|v| !v.trim().is_empty())
}
/// Without the feature the variable name is not even in the binary (CI checks the release executable for it).
#[cfg(not(feature = "uat"))]
pub fn test_hooks_enabled(_env: &std::collections::HashMap<String, String>) -> bool { false }

#[cfg(feature = "uat")]
fn init_test_hooks(env: &std::collections::HashMap<String, String>) { uat::init(env); }
#[cfg(not(feature = "uat"))]
fn init_test_hooks(_env: &std::collections::HashMap<String, String>) {}

#[cfg(feature = "uat")]
fn test_user_data() -> Option<PathBuf> { uat::user_data() }
#[cfg(not(feature = "uat"))]
fn test_user_data() -> Option<PathBuf> { None }

#[tauri::command]
async fn tm_invoke(app: AppHandle, channel: String, args: Vec<Value>) -> Result<Value, String> {
    let host = TauriHost(app);
    #[cfg(feature = "uat")]
    if let Some(answer) = uat::dialog_answer(&channel, &args) { return Ok(answer); }
    let result = match shell::handle(&host, &channel, &args).await {
        Some(r) => r,
        None => dispatch::call(&host, &channel, &args).await,
    };
    if channel == "store:set" && result.is_ok() {
        shell::note_store_write(&host, &args);
        if args.first().and_then(Value::as_str) == Some("settings") { tm_git::service().locator.invalidate(); }
    }
    result
}

const PREVIEW_CSP: &str = "default-src 'self' data: blob:; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src * data: blob:; connect-src 'none'";

fn mime(p: &std::path::Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html", Some("css") => "text/css", Some("js" | "mjs") => "text/javascript", Some("json") => "application/json",
        Some("svg") => "image/svg+xml", Some("png") => "image/png", Some("jpg" | "jpeg") => "image/jpeg", Some("gif") => "image/gif", Some("webp") => "image/webp",
        Some("ico") => "image/x-icon", Some("woff") => "font/woff", Some("woff2") => "font/woff2", Some("ttf") => "font/ttf", Some("md" | "txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

/// `textmason-preview://<token>/<path>` serves only the folder registered for that token (Markdown/HTML preview).
fn preview_response(app: &AppHandle, req: &tauri::http::Request<Vec<u8>>) -> Response<Vec<u8>> {
    let status = |c: StatusCode| Response::builder().status(c).body(Vec::new()).unwrap_or_default();
    let uri = req.uri();
    let host = uri.host().unwrap_or("").split('.').next().unwrap_or("");
    // On Windows the scheme is served as http://textmason-preview.localhost/<token>/...; elsewhere the token is the host.
    let (token, rest) = if host == "textmason-preview" {
        let p = uri.path().trim_start_matches('/');
        p.split_once('/').map(|(t, r)| (t.to_string(), r.to_string())).unwrap_or((p.to_string(), String::new()))
    } else {
        (host.to_string(), uri.path().trim_start_matches('/').to_string())
    };
    let root = match app.state::<shell::Shell>().previews.lock().ok().and_then(|m| m.get(&token).cloned()) { Some(r) => r, None => return status(StatusCode::FORBIDDEN) };
    let decoded = percent_decode(&rest);
    let full = match std::fs::canonicalize(root.join(&decoded)) { Ok(f) => f, Err(_) => return status(StatusCode::NOT_FOUND) };
    if !full.starts_with(&root) { return status(StatusCode::FORBIDDEN); }
    match std::fs::read(&full) {
        Ok(body) => Response::builder().header(header::CONTENT_TYPE, mime(&full)).header("content-security-policy", PREVIEW_CSP).body(body).unwrap_or_default(),
        Err(_) => status(StatusCode::NOT_FOUND),
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = if b[i] == b'%' && i + 2 < b.len() { s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) } else { None };
        match hex { Some(v) => { out.push(v); i += 3; } None => { out.push(b[i]); i += 1; } }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn create_window(app: &tauri::App) -> tauri::Result<()> {
    let state_file = TauriHost(app.handle().clone()).user_data().join("window-state.json");
    let st = winstate::load(&state_file);
    let script = format!("window.__TM_PLATFORM__ = {:?};\n{}", tm_core::platform(), include_str!("bridge.js"));
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("TextMason").inner_size(st.width, st.height).min_inner_size(600.0, 400.0)
        .initialization_script(script);
    // Portable: the web view's own storage (WebView2 profile) stays beside the executable too.
    if let Some(dir) = portable_dir() { builder = builder.data_directory(dir.join("webview")); }
    let w = builder.build()?;
    if let (Some(x), Some(y)) = (st.x, st.y) { let _ = w.set_position(PhysicalPosition::new(x, y)); }
    if st.maximized { let _ = w.maximize(); }
    let handle = app.handle().clone();
    w.on_window_event(move |ev| match ev {
        WindowEvent::CloseRequested { api, .. } => {
            if let Some(w) = handle.get_webview_window("main") {
                let size: PhysicalSize<u32> = w.inner_size().unwrap_or_default();
                let pos = w.outer_position().unwrap_or_default();
                let sf = w.scale_factor().unwrap_or(1.0);
                let maximized = w.is_maximized().unwrap_or(false);
                let prev = winstate::load(&state_file);
                let (width, height) = if maximized { (prev.width, prev.height) } else { (size.width as f64 / sf, size.height as f64 / sf) };
                winstate::save(&state_file, &winstate::WinState { width, height, x: Some(pos.x as f64), y: Some(pos.y as f64), maximized });
            }
            if !handle.state::<shell::Shell>().closing.load(Ordering::SeqCst) {
                api.prevent_close();
                shell::request_close(&handle);
            }
        }
        WindowEvent::Focused(true) => { let _ = handle.emit("tm:event", json!({ "channel": "app:focus", "payload": null })); }
        _ => {}
    });
    Ok(())
}

/// A process started with Ctrl+C disabled (some launchers and CI services do this) passes that on to every child, and
/// then Ctrl+C in the integrated terminal cannot stop a running command. Re-enable it so terminals inherit normal handling.
#[cfg(windows)]
fn enable_ctrl_c_for_children() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    // SAFETY: a documented Win32 call with a null handler; it only changes this process's Ctrl+C flag.
    unsafe { SetConsoleCtrlHandler(None, 0); }
}

pub fn run() {
    #[cfg(windows)]
    enable_ctrl_c_for_children();
    let env: std::collections::HashMap<String, String> = std::env::vars().collect();
    if test_hooks_enabled(&env) { init_test_hooks(&env); }
    let mut b = tauri::Builder::default();
    // A second launch passes its files to the running window instead of opening another app.
    b = b.plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
        let files = shell::argv_files(&argv.into_iter().skip(1).collect::<Vec<_>>(), std::path::Path::new(&cwd));
        TauriHost(app.clone()).emit("open-files", json!(files));
        if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.set_focus(); }
    }));
    b = b.plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(shell::Shell::default())
        .register_uri_scheme_protocol("textmason-preview", |ctx, req| preview_response(ctx.app_handle(), &req));
    #[cfg(feature = "uat")]
    let b = b.invoke_handler(tauri::generate_handler![tm_invoke, uat::tm_uat_reply]);
    #[cfg(not(feature = "uat"))]
    let b = b.invoke_handler(tauri::generate_handler![tm_invoke]);
    b.on_menu_event(|app, ev| {
            let id = ev.id().as_ref();
            let host = TauriHost(app.clone());
            if let Some(path) = id.strip_prefix(menu::RECENT_PREFIX) { host.emit("open-files", json!([path])); }
            else if id != "recent:none" { host.emit("command", json!(id)); }
        })
        .setup(|app| {
            // before anything reads settings; portable copies and test runs keep to their own folder
            if test_user_data().is_none() && portable_dir().is_none() {
                if let Ok(config) = app.path().config_dir() {
                    migrate::from_electron(&config.join("TextMason"), &TauriHost(app.handle().clone()).user_data());
                }
            }
            let _rt = tauri::async_runtime::handle().inner().enter(); // the watcher spawns tokio tasks
            tm_files::start_watcher(std::sync::Arc::new(TauriHost(app.handle().clone())));
            create_window(app)?;
            shell::rebuild_menu(&TauriHost(app.handle().clone()));
            #[cfg(feature = "uat")]
            uat::start(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("TextMason failed to start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decoding_handles_utf8_and_stray_percent_signs() {
        assert_eq!(percent_decode("a%20b%C3%A9"), "a bé");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn portable_marker_next_to_the_executable_moves_user_data_beside_it() {
        let exe = Path::new("/apps/TextMason/textmason.exe");
        let only = |name: &'static str| move |p: &Path| p == Path::new("/apps/TextMason").join(name);
        assert_eq!(portable_data_dir(exe, only("portable")), Some(PathBuf::from("/apps/TextMason/data")));
        assert_eq!(portable_data_dir(exe, only("TextMason.portable")), Some(PathBuf::from("/apps/TextMason/data")));
        assert_eq!(portable_data_dir(exe, only("portable.txt")), None);
        assert_eq!(portable_data_dir(exe, |_| false), None);
        assert_eq!(portable_data_dir(Path::new("textmason"), |_| true), Some(PathBuf::from("data")));
        assert_eq!(portable_data_dir(Path::new("/"), |_| true), None);
    }

    #[test]
    fn portable_detection_on_real_files() {
        let dir = tm_core::testing::temp_dir("portable");
        let exe = dir.join("textmason.exe");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(portable_data_dir(&exe, Path::is_file), None);
        std::fs::create_dir(dir.join("portable")).unwrap(); // a folder named like the marker does not count
        assert_eq!(portable_data_dir(&exe, Path::is_file), None);
        std::fs::write(dir.join("TextMason.portable"), b"").unwrap();
        assert_eq!(portable_data_dir(&exe, Path::is_file), Some(dir.join("data")));
    }

    #[cfg(not(feature = "uat"))]
    #[test]
    fn release_build_ignores_the_test_variables() {
        let env = [("TEXTMASON_UAT", "test/uat/uat.mjs"), ("TEXTMASON_UAT_OUT", "r.json")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        assert!(!test_hooks_enabled(&env));
        assert_eq!(test_user_data(), None);
    }

    #[cfg(feature = "uat")]
    #[test]
    fn test_build_honours_the_test_variables() {
        let env = [("TEXTMASON_UAT", "test/uat/uat.mjs")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        assert!(test_hooks_enabled(&env));
        assert!(!test_hooks_enabled(&Default::default()));
    }

    #[test]
    fn mime_types_for_preview_assets() {
        assert_eq!(mime(std::path::Path::new("a/B.HTML")), "text/html");
        assert_eq!(mime(std::path::Path::new("x.woff2")), "font/woff2");
        assert_eq!(mime(std::path::Path::new("x.bin")), "application/octet-stream");
    }
}
