mod dispatch;

use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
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
        let labels: Vec<String> = buttons.iter().map(|s| s.to_string()).collect();
        match labels.len() {
            0 | 1 => { self.0.dialog().message(detail).title(title).blocking_show(); 0 }
            2 => usize::from(!self.0.dialog().message(detail).title(title)
                .buttons(MessageDialogButtons::OkCancelCustom(labels[0].clone(), labels[1].clone())).blocking_show()),
            _ => {
                // The native box takes at most two custom buttons; with more, the list is shown and the last one is the "closed" answer.
                self.0.dialog().message(detail).title(title).blocking_show();
                labels.len() - 1
            }
        }
    }
}

#[tauri::command]
async fn tm_invoke(app: AppHandle, channel: String, args: Vec<Value>) -> Result<Value, String> {
    dispatch::call(&TauriHost(app), &channel, &args).await
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![tm_invoke])
        .setup(|app| {
            let script = format!("window.__TM_PLATFORM__ = {:?};\n{}", tm_core::platform(), include_str!("bridge.js"));
            WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("TextMason").inner_size(1400.0, 900.0).min_inner_size(600.0, 400.0)
                .initialization_script(script)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("TextMason failed to start");
}
