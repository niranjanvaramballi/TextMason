mod dispatch;
mod menu;
mod shell;
mod winstate;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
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
        let d = self.0.path().app_data_dir().unwrap_or_else(|_| std::env::temp_dir().join("TextMason"));
        let _ = std::fs::create_dir_all(&d);
        d
    }
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize {
        self.ask_with_kind(title, detail, buttons, tauri_plugin_dialog::MessageDialogKind::Info)
    }
}

#[tauri::command]
async fn tm_invoke(app: AppHandle, channel: String, args: Vec<Value>) -> Result<Value, String> {
    let host = TauriHost(app);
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
    let w = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("TextMason").inner_size(st.width, st.height).min_inner_size(600.0, 400.0)
        .initialization_script(script).build()?;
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

pub fn run() {
    let mut b = tauri::Builder::default();
    // A second launch passes its files to the running window instead of opening another app.
    b = b.plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
        let files = shell::argv_files(&argv.into_iter().skip(1).collect::<Vec<_>>(), std::path::Path::new(&cwd));
        TauriHost(app.clone()).emit("open-files", json!(files));
        if let Some(w) = app.get_webview_window("main") { let _ = w.unminimize(); let _ = w.set_focus(); }
    }));
    b.plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(shell::Shell::default())
        .register_uri_scheme_protocol("textmason-preview", |ctx, req| preview_response(ctx.app_handle(), &req))
        .invoke_handler(tauri::generate_handler![tm_invoke])
        .on_menu_event(|app, ev| {
            let id = ev.id().as_ref();
            let host = TauriHost(app.clone());
            if let Some(path) = id.strip_prefix(menu::RECENT_PREFIX) { host.emit("open-files", json!([path])); }
            else if id != "recent:none" { host.emit("command", json!(id)); }
        })
        .setup(|app| {
            let _rt = tauri::async_runtime::handle().inner().enter(); // the watcher spawns tokio tasks
            tm_files::start_watcher(std::sync::Arc::new(TauriHost(app.handle().clone())));
            create_window(app)?;
            shell::rebuild_menu(&TauriHost(app.handle().clone()));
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
    fn mime_types_for_preview_assets() {
        assert_eq!(mime(std::path::Path::new("a/B.HTML")), "text/html");
        assert_eq!(mime(std::path::Path::new("x.woff2")), "font/woff2");
        assert_eq!(mime(std::path::Path::new("x.bin")), "application/octet-stream");
    }
}
