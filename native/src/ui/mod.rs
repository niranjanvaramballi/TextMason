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
// ---- Compare, merge, Git tools, language server tools, previews
pub mod changes_pane;
pub mod compare_view;
pub mod debug_tools;
pub mod diff_pane;
pub mod context_menu;
pub mod editor_overlay;
pub mod ext_host;
pub mod notices;
pub mod flow;
pub mod git_view;
pub mod graph_pane;
pub mod hex_pane;
pub mod merge_pane;
pub mod merge_view;
pub mod rebase_pane;
pub mod lsp_actions;
pub mod markdown_view;
pub mod panes;
pub mod preview_pane;
pub mod quick_pick;
pub mod results_view;
// ---- File, Edit, Search, View, Text, Language, Tools and Help commands
pub mod clips;
pub mod completions;
pub mod editing;
pub mod files;
pub mod find_panel;
pub mod help;
pub mod large_view;
pub mod macros_view;
pub mod menu_bar;
pub mod navigate;
pub mod on_top;
pub mod side_views;
pub mod spell_view;
pub mod stores;
pub mod text_commands;
pub mod user_tools;
pub mod view_commands;
#[cfg(all(test, feature = "test-support"))]
mod testkit;
#[cfg(all(test, feature = "test-support"))]
mod feature_kit;

use crate::host::NativeHost;
use crate::services::Services;
use gpui::{px, size, App, AppContext, Bounds, Focusable, TitlebarOptions, WindowBounds, WindowOptions};
use workbench::Workbench;

/// Start the app; folders on the command line open in the explorer, files in tabs.
pub fn run(args: Vec<String>) -> Result<(), String> {
    let (host, events) = NativeHost::new();
    let services = Services::new(host).map_err(|e| format!("Could not start the service runtime: {e}"))?;
    services.start();
    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        cx.bind_keys(actions::key_bindings(cfg!(target_os = "macos"), cx));
        // ---- everything the services started ends with the app
        let svc = services.clone();
        cx.on_app_quit(move |_| {
            // here and not in the future: GPUI gives that only a tenth of a second
            svc.stop();
            async {}
        })
        .detach();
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
            wb.update(cx, |wb, cx| wb.start(args, cx));
            // ---- installed extensions start with the app (ui::ext_host)
            wb.update(cx, |wb, cx| wb.start_extensions(cx));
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
