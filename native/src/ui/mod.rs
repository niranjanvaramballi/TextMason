//! GPUI views. Everything visual is declared in Rust: layout with GPUI's flexbox builders, colours from
//! [`crate::theme`], icons from embedded SVG paths.
pub mod actions;
pub mod assets;
pub mod editor_element;
pub mod workbench;
// ---- Find in Files, Go to File, Run and Debug views
pub mod debug_view;
pub mod search_view;
// ---- Terminal and Source Control views
pub mod scm_view;
pub mod terminal_view;
pub mod text_input;
// ---- saving, closing and crash recovery
pub mod lifecycle;
pub mod explorer_view;
pub mod lsp_view;
pub mod editor_mouse;
// ---- Settings, AI, Remote and Extensions views
pub mod ai_view;
pub mod dialog_view;
pub mod extensions_view;
pub mod features;
pub mod remote_view;
pub mod settings_view;
pub mod text_field;
#[cfg(all(test, feature = "test-support"))]
mod testkit;
#[cfg(all(test, feature = "test-support"))]
mod feature_kit;

use crate::host::NativeHost;
use crate::services::Services;
use gpui::{px, size, App, AppContext, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions};
use std::path::PathBuf;
use workbench::Workbench;

/// Start the app; folders on the command line open in the explorer, files in tabs.
pub fn run(args: Vec<PathBuf>) -> Result<(), String> {
    let (host, events) = NativeHost::new();
    let services = Services::new(host).map_err(|e| format!("Could not start the service runtime: {e}"))?;
    services.start();
    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.bind_keys(actions::key_bindings(cfg!(target_os = "macos"), cx));
        // ---- language servers end with the app
        cx.on_app_quit(|_| async { tm_lsp::kill_all() }).detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("TextMason".into()), ..Default::default() }),
            app_id: Some("textmason-native".into()),
            window_min_size: Some(size(px(600.), px(400.))),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let wb = cx.new(|cx| Workbench::new(services, events, cx));
            window.focus(&wb.focus_handle(cx), cx);
            wb.update(cx, |wb, cx| {
                wb.restore_unsaved(cx);
                for a in args {
                    if a.is_dir() {
                        wb.open_folder(a, cx);
                    } else {
                        wb.open_path(a, cx);
                    }
                }
            });
            wb
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opened.await {
                eprintln!("TextMason could not open its window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}
