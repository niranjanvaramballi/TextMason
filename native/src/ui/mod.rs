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
pub mod breadcrumbs;
pub mod occurrences;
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
pub mod java_view;
pub mod large_view;
pub mod macros_view;
pub mod menu_bar;
pub mod navigate;
pub mod on_top;
pub mod peek;
pub mod side_views;
pub mod spell_view;
pub mod stores;
pub mod tab_menu;
pub mod text_commands;
pub mod user_tools;
pub mod view_commands;
#[cfg(not(any(windows, target_os = "macos")))]
mod question;
#[cfg(not(any(windows, target_os = "macos")))]
mod x11_place;
#[cfg(all(test, feature = "test-support"))]
mod testkit;
#[cfg(all(test, feature = "test-support"))]
mod feature_kit;
// ---- a settings folder of version 0.3.0 opened by this one
#[cfg(all(test, feature = "test-support"))]
mod upgrade_tests;
// ---- a second start, the place of the window and questions of the services
#[cfg(all(test, feature = "test-support"))]
mod instance_tests;

use crate::host::NativeHost;
use crate::services::Services;
use crate::instance::{self, Claim, Request};
use crate::win_state;
use gpui::{px, size, App, AppContext, DisplayId, Focusable, TitlebarOptions, WindowBounds, WindowOptions};
use workbench::Workbench;

/// Start the app; folders on the command line open in the explorer, files in tabs. With TextMason already running on the
/// same settings folder, that one opens them.
pub fn run(args: Vec<String>) -> Result<(), String> {
    crate::startup::need_desktop()?;
    let (host, events) = NativeHost::new();
    let folder = tm_core::Host::user_data(&host);
    let mut instance = match instance::claim(&folder, &instance::targets(&args, &std::env::current_dir().unwrap_or_default())) {
        Claim::HandedOver => return Ok(()),
        Claim::Run(i) => i,
    };
    crate::migrate::on_start(&folder);
    let services = Services::new(host).map_err(|e| format!("Could not start the service runtime: {e}"))?;
    services.start();
    let (to_window, requests) = futures::channel::mpsc::unbounded();
    if let Some(Err(e)) = instance.as_mut().map(|i| services.enter(|| i.listen(to_window.clone()))) {
        eprintln!("Another start of TextMason will open its own window: {e}");
    }
    let instance = std::rc::Rc::new(std::cell::RefCell::new(instance));
    crate::startup::watch();
    let app = gpui_platform::application().with_assets(assets::Assets);
    // macOS never starts a second copy: it tells the running one
    app.on_open_urls(move |urls| {
        let _ = to_window.unbounded_send(Request { targets: instance::from_urls(&urls), taken: futures::channel::oneshot::channel().0 });
    });
    app.run(move |cx: &mut App| {
        cx.bind_keys(actions::key_bindings(crate::keymap::MAC, cx));
        #[cfg(not(any(windows, target_os = "macos")))]
        cx.set_prompt_builder(question::build);
        // ---- everything the services started ends with the app
        let (svc, held) = (services.clone(), instance.clone());
        cx.on_app_quit(move |_| {
            // here and not in the future: GPUI gives that only a tenth of a second
            svc.stop();
            // last, so that the next start finds everything saved
            held.borrow_mut().take();
            async {}
        })
        .detach();
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let (window_bounds, display_id) = place(&folder, cx);
        #[cfg(any(windows, target_os = "macos"))]
        let first = window_bounds;
        #[cfg(not(any(windows, target_os = "macos")))]
        let first = x11_place::at_first(window_bounds, cx);
        let options = WindowOptions {
            window_bounds: Some(first),
            display_id,
            titlebar: Some(TitlebarOptions { title: Some("TextMason".into()), ..Default::default() }),
            // matches StartupWMClass in TextMason.desktop, so docks show the icon and group the windows
            app_id: Some("textmason".into()),
            window_min_size: Some(size(px(win_state::MIN.0), px(win_state::MIN.1))),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            #[cfg(not(any(windows, target_os = "macos")))]
            x11_place::settle(window, window_bounds);
            let wb = cx.new(|cx| Workbench::new(services, events, cx));
            window.focus(&wb.focus_handle(cx), cx);
            wb.update(cx, |wb, cx| wb.start(args, cx));
            // ---- installed extensions start with the app (ui::ext_host)
            wb.update(cx, |wb, cx| wb.start_extensions(cx));
            wb
        });
        cx.spawn(async move |cx| match opened.await {
            Ok(window) => {
                crate::startup::done();
                files::take_requests(window, requests, cx).await;
            }
            Err(e) => {
                // another start may try while the message is open
                instance.borrow_mut().take();
                crate::startup::failed(&format!("{e:#}"));
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}

/// Where the window was at the end of the last run, on a screen that is still connected.
fn place(folder: &std::path::Path, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let main = cx.primary_display();
    let others = cx.displays().into_iter().filter(|d| main.as_ref().is_none_or(|m| m.id() != d.id()));
    let displays: Vec<_> = main.iter().cloned().chain(others).collect();
    let screens: Vec<_> = displays.iter().map(|d| win_state::Screen { id: d.uuid().ok().map(|id| id.to_string()), area: d.visible_bounds() }).collect();
    let (bounds, screen) = win_state::load(folder).place(&screens);
    (bounds, screen.map(|i| displays[i].id()))
}
