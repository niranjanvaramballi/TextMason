//! Every command in one table: the GPUI action, its palette title (empty = not listed), default keys and handler.
//! Key strings use GPUI syntax plus three shorthands resolved per platform by [`key_for_platform`]:
//! `mac:` / `pc:` restrict a binding to macOS or to Windows and Linux, and `word-` is Alt on macOS and Ctrl elsewhere.
use super::workbench::Workbench;
use crate::editor::Motion;
use crate::state::{EditCmd, FindToggle};
use crate::view::FoldCmd;
use gpui::{Action, App, Context, Div, InteractiveElement, KeyBinding, KeyBindingContextPredicate, Window};
use std::rc::Rc;

pub const CONTEXT: &str = "Workbench";

macro_rules! commands {
    ($( $name:ident, $title:expr, [$($key:literal),*], |$wb:ident, $window:ident, $cx:ident| $body:expr; )*) => {
        gpui::actions!(textmason, [$($name),*]);

        /// (title, keys, action constructor) for every command, in table order.
        pub fn table() -> Vec<(&'static str, &'static [&'static str], fn() -> Box<dyn Action>)> {
            vec![$(($title, &[$($key),*], || Box::new($name))),*]
        }

        pub fn register(el: Div, cx: &mut Context<Workbench>) -> Div {
            el $( .on_action(cx.listener(|$wb: &mut Workbench, _: &$name, $window: &mut Window, $cx: &mut Context<Workbench>| { $body; })) )*
        }
    };
}

commands! {
    MoveLeft, "", ["left"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Left, false), cx);
    MoveRight, "", ["right"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Right, false), cx);
    MoveUp, "", ["up"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Up, false), cx);
    MoveDown, "", ["down"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Down, false), cx);
    SelectLeft, "", ["shift-left"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Left, true), cx);
    SelectRight, "", ["shift-right"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Right, true), cx);
    SelectUp, "", ["shift-up"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Up, true), cx);
    SelectDown, "", ["shift-down"], |w, _win, cx| w.edit(EditCmd::Move(Motion::Down, true), cx);
    MoveWordLeft, "", ["word-left"], |w, _win, cx| w.edit(EditCmd::Move(Motion::WordLeft, false), cx);
    MoveWordRight, "", ["word-right"], |w, _win, cx| w.edit(EditCmd::Move(Motion::WordRight, false), cx);
    SelectWordLeft, "", ["word-shift-left"], |w, _win, cx| w.edit(EditCmd::Move(Motion::WordLeft, true), cx);
    SelectWordRight, "", ["word-shift-right"], |w, _win, cx| w.edit(EditCmd::Move(Motion::WordRight, true), cx);
    MoveLineStart, "", ["home", "mac:cmd-left"], |w, _win, cx| w.edit(EditCmd::Move(Motion::LineStart, false), cx);
    MoveLineEnd, "", ["end", "mac:cmd-right"], |w, _win, cx| w.edit(EditCmd::Move(Motion::LineEnd, false), cx);
    SelectLineStart, "", ["shift-home", "mac:cmd-shift-left"], |w, _win, cx| w.edit(EditCmd::Move(Motion::LineStart, true), cx);
    SelectLineEnd, "", ["shift-end", "mac:cmd-shift-right"], |w, _win, cx| w.edit(EditCmd::Move(Motion::LineEnd, true), cx);
    MoveDocStart, "Go: Go to Beginning of File", ["pc:ctrl-home", "mac:cmd-up"], |w, _win, cx| w.edit(EditCmd::Move(Motion::DocStart, false), cx);
    MoveDocEnd, "Go: Go to End of File", ["pc:ctrl-end", "mac:cmd-down"], |w, _win, cx| w.edit(EditCmd::Move(Motion::DocEnd, false), cx);
    SelectDocStart, "", ["pc:ctrl-shift-home", "mac:cmd-shift-up"], |w, _win, cx| w.edit(EditCmd::Move(Motion::DocStart, true), cx);
    SelectDocEnd, "", ["pc:ctrl-shift-end", "mac:cmd-shift-down"], |w, _win, cx| w.edit(EditCmd::Move(Motion::DocEnd, true), cx);
    PageUp, "", ["pageup"], |w, _win, cx| w.edit(EditCmd::Move(Motion::PageUp(0), false), cx);
    PageDown, "", ["pagedown"], |w, _win, cx| w.edit(EditCmd::Move(Motion::PageDown(0), false), cx);
    SelectPageUp, "", ["shift-pageup"], |w, _win, cx| w.edit(EditCmd::Move(Motion::PageUp(0), true), cx);
    SelectPageDown, "", ["shift-pagedown"], |w, _win, cx| w.edit(EditCmd::Move(Motion::PageDown(0), true), cx);
    Backspace, "", ["backspace", "shift-backspace"], |w, _win, cx| w.edit(EditCmd::Backspace, cx);
    Delete, "", ["delete"], |w, _win, cx| w.edit(EditCmd::Delete, cx);
    DeleteWordLeft, "", ["word-backspace"], |w, _win, cx| w.edit(EditCmd::DeleteWordLeft, cx);
    DeleteWordRight, "", ["word-delete"], |w, _win, cx| w.edit(EditCmd::DeleteWordRight, cx);
    Enter, "", ["enter"], |w, win, cx| w.enter(false, win, cx);
    ShiftEnter, "", ["shift-enter"], |w, win, cx| w.enter(true, win, cx);
    Tab, "", ["tab"], |w, _win, cx| w.edit(EditCmd::Tab, cx);
    Outdent, "Edit: Outdent Line", ["shift-tab"], |w, _win, cx| w.edit(EditCmd::Outdent, cx);
    Escape, "", ["escape"], |w, _win, cx| w.edit(EditCmd::Escape, cx);
    Undo, "Edit: Undo", ["secondary-z"], |w, _win, cx| w.edit(EditCmd::Undo, cx);
    Redo, "Edit: Redo", ["secondary-shift-z", "pc:ctrl-y"], |w, _win, cx| w.edit(EditCmd::Redo, cx);
    Copy, "Edit: Copy", ["secondary-c"], |w, _win, cx| w.copy(cx);
    Cut, "Edit: Cut", ["secondary-x"], |w, _win, cx| w.cut(cx);
    Paste, "Edit: Paste", ["secondary-v"], |w, _win, cx| w.paste(cx);
    SelectAll, "Selection: Select All", ["secondary-a"], |w, _win, cx| w.edit(EditCmd::SelectAll, cx);
    SelectNextOccurrence, "Selection: Add Next Occurrence", ["secondary-d"], |w, _win, cx| w.edit(EditCmd::SelectNextOccurrence, cx);
    SelectAllOccurrences, "Selection: Select All Occurrences", ["secondary-shift-l"], |w, _win, cx| w.edit(EditCmd::SelectAllOccurrences, cx);
    AddCursorAbove, "Selection: Add Cursor Above", ["pc:ctrl-alt-up", "mac:cmd-alt-up"], |w, _win, cx| w.edit(EditCmd::AddCaretAbove, cx);
    AddCursorBelow, "Selection: Add Cursor Below", ["pc:ctrl-alt-down", "mac:cmd-alt-down"], |w, _win, cx| w.edit(EditCmd::AddCaretBelow, cx);
    DeleteLine, "Edit: Delete Line", ["secondary-shift-k"], |w, _win, cx| w.edit(EditCmd::DeleteLine, cx);
    NewFile, "File: New File", ["secondary-n"], |w, _win, cx| w.new_file(cx);
    OpenFile, "File: Open File…", ["secondary-o"], |w, win, cx| w.open_file_dialog(win, cx);
    OpenFolder, "File: Open Folder…", ["secondary-k secondary-o"], |w, win, cx| w.open_folder_dialog(win, cx);
    Save, "File: Save", ["secondary-s"], |w, win, cx| w.save(false, win, cx);
    SaveAs, "File: Save As…", ["secondary-shift-s"], |w, win, cx| w.save(true, win, cx);
    ToggleEol, "File: Change Line Ending (LF/CRLF)", [], |w, _win, cx| w.toggle_eol(cx);
    CloseEditor, "View: Close Editor", ["secondary-w"], |w, win, cx| w.close_active(win, cx);
    NextEditor, "View: Next Editor", ["ctrl-tab"], |w, _win, cx| w.cycle_tab(true, cx);
    PreviousEditor, "View: Previous Editor", ["ctrl-shift-tab"], |w, _win, cx| w.cycle_tab(false, cx);
    CommandPalette, "View: Command Palette", ["secondary-shift-p", "f1"], |w, _win, cx| w.open_palette(cx);
    ToggleSidebar, "View: Toggle Sidebar", ["secondary-b"], |w, _win, cx| w.toggle_sidebar(cx);
    ToggleTheme, "Preferences: Toggle Light/Dark Theme", [], |w, win, cx| w.toggle_theme(win, cx);
    Find, "Find: Find", ["secondary-f"], |w, _win, cx| w.open_find(false, cx);
    Replace, "Find: Replace", ["pc:ctrl-h", "mac:cmd-alt-f"], |w, _win, cx| w.open_find(true, cx);
    FindNext, "Find: Find Next", ["f3", "mac:cmd-g"], |w, _win, cx| w.find_step(false, cx);
    FindPrevious, "Find: Find Previous", ["shift-f3", "mac:cmd-shift-g"], |w, _win, cx| w.find_step(true, cx);
    ReplaceAll, "Find: Replace All", ["secondary-alt-enter"], |w, _win, cx| w.replace_all(cx);
    ToggleMatchCase, "Find: Toggle Match Case", ["alt-c"], |w, _win, cx| w.toggle_find_option(FindToggle::Case, cx);
    ToggleWholeWord, "Find: Toggle Whole Word", ["alt-w"], |w, _win, cx| w.toggle_find_option(FindToggle::Word, cx);
    ToggleRegex, "Find: Toggle Regular Expression", ["alt-r"], |w, _win, cx| w.toggle_find_option(FindToggle::Regex, cx);
    Quit, "File: Exit", ["secondary-q"], |w, win, cx| w.quit(win, cx);
    // ---- Find in Files, Go to File, Run and Debug (ui::search_view, ui::debug_view)
    QuickOpen, "Go: Go to File…", ["secondary-p"], |w, win, cx| w.open_quick_open(win, cx);
    FindInFiles, "Search: Find in Files", ["secondary-shift-f"], |w, win, cx| w.show_search(false, win, cx);
    ReplaceInFiles, "Search: Replace in Files", ["secondary-shift-h"], |w, win, cx| w.show_search(true, win, cx);
    ReplaceAllInFiles, "Search: Replace All in Files", [], |w, win, cx| w.search_replace_all(win, cx);
    CancelSearch, "Search: Cancel Search", [], |w, _win, cx| w.cancel_search(cx);
    ShowRunAndDebug, "View: Show Run and Debug", ["secondary-shift-d"], |w, _win, cx| w.show_debug(cx);
    DebugContinue, "Debug: Start / Continue", ["f5"], |w, _win, cx| w.debug_continue(cx);
    DebugStop, "Debug: Stop", ["shift-f5"], |w, _win, cx| w.debug_stop(cx);
    DebugRestart, "Debug: Restart", ["secondary-shift-f5"], |w, _win, cx| w.debug_restart(cx);
    DebugPause, "Debug: Pause", ["f6"], |w, _win, cx| w.debug_pause(cx);
    DebugStepOver, "Debug: Step Over", ["f10"], |w, _win, cx| w.debug_step("next", cx);
    DebugStepInto, "Debug: Step Into", ["f11"], |w, _win, cx| w.debug_step("stepIn", cx);
    DebugStepOut, "Debug: Step Out", ["shift-f11"], |w, _win, cx| w.debug_step("stepOut", cx);
    ToggleBreakpoint, "Debug: Toggle Breakpoint", ["f9"], |w, _win, cx| w.toggle_breakpoint_at_caret(cx);
    ToggleDebugConsole, "View: Toggle Debug Console", ["secondary-shift-y"], |w, _win, cx| { w.state.debug.console_open = !w.state.debug.console_open; cx.notify() };
    // ---- Terminal and Source Control (ui::terminal_view, ui::scm_view)
    ToggleTerminal, "View: Toggle Terminal", ["ctrl-`"], |w, win, cx| w.toggle_terminal(win, cx);
    NewTerminal, "Terminal: New Terminal", ["ctrl-shift-`"], |w, win, cx| w.new_terminal(win, cx);
    KillTerminal, "Terminal: Kill the Active Terminal", [], |w, win, cx| w.kill_terminal(win, cx);
    ClearTerminal, "Terminal: Clear", [], |w, _win, cx| w.clear_terminal(cx);
    ShowScm, "View: Show Source Control", ["ctrl-shift-g"], |w, _win, cx| w.show_scm(cx);
    GitRefresh, "Git: Refresh", [], |w, _win, cx| w.git_refresh(cx);
    GitCommit, "Git: Commit", [], |w, win, cx| w.git_commit(false, win, cx);
    GitCommitPush, "Git: Commit & Push", [], |w, win, cx| w.git_commit(true, win, cx);
    GitPull, "Git: Pull", [], |w, _win, cx| w.git_op("pull", "Pulled.", cx);
    GitPush, "Git: Push", [], |w, _win, cx| w.git_op("push", "Pushed.", cx);
    GitFetch, "Git: Fetch", [], |w, _win, cx| w.git_op("fetch", "Fetched.", cx);
    GitCheckout, "Git: Switch Branch…", [], |w, _win, cx| w.git_switch_branch(cx);
    GitCreateBranch, "Git: Create Branch…", [], |w, _win, cx| w.git_create_branch(cx);
    GitLocate, "Git: Locate Git…", [], |w, _win, cx| w.git_locate(cx);
    // ---- Explorer and encodings (ui::explorer_view, ui::lifecycle)
    FocusExplorer, "View: Show Explorer", ["secondary-shift-e"], |w, _win, cx| w.focus_explorer(cx);
    ExplorerNewFile, "Explorer: New File…", [], |w, _win, cx| w.new_entry(false, None, cx);
    ExplorerNewFolder, "Explorer: New Folder…", [], |w, _win, cx| w.new_entry(true, None, cx);
    ExplorerRename, "File: Rename…", ["f2"], |w, _win, cx| w.rename_entry(None, cx);
    ExplorerRefresh, "Explorer: Refresh", [], |w, _win, cx| w.refresh_explorer(cx);
    ReopenWithEncoding, "File: Reopen with Encoding…", [], |w, _win, cx| w.pick_encoding(false, cx);
    SaveWithEncoding, "File: Save with Encoding…", [], |w, _win, cx| w.pick_encoding(true, cx);
    // ---- word wrap, folding and line commands (crate::view, ui::editor_mouse)
    ToggleWordWrap, "View: Toggle Word Wrap", ["alt-z"], |w, _win, cx| w.toggle_wrap(cx);
    Fold, "Fold: Fold", ["pc:ctrl-shift-[", "pc:ctrl-{", "mac:cmd-alt-["], |w, _win, cx| w.fold(FoldCmd::Fold, cx);
    Unfold, "Fold: Unfold", ["pc:ctrl-shift-]", "pc:ctrl-}", "mac:cmd-alt-]"], |w, _win, cx| w.fold(FoldCmd::Unfold, cx);
    ToggleFold, "Fold: Toggle Fold", ["secondary-k secondary-l"], |w, _win, cx| w.fold(FoldCmd::Toggle, cx);
    FoldAll, "Fold: Fold All", ["secondary-k secondary-0"], |w, _win, cx| w.fold(FoldCmd::FoldAll, cx);
    UnfoldAll, "Fold: Unfold All", ["secondary-k secondary-j"], |w, _win, cx| w.fold(FoldCmd::UnfoldAll, cx);
    ToggleComment, "Edit: Toggle Line Comment", ["secondary-/"], |w, _win, cx| w.edit(EditCmd::ToggleComment, cx);
    MoveLineUp, "Selection: Move Line Up", ["alt-up"], |w, _win, cx| w.edit(EditCmd::MoveLines(false), cx);
    MoveLineDown, "Selection: Move Line Down", ["alt-down"], |w, _win, cx| w.edit(EditCmd::MoveLines(true), cx);
    CopyLineUp, "Selection: Copy Line Up", ["shift-alt-up"], |w, _win, cx| w.edit(EditCmd::CopyLines(false), cx);
    CopyLineDown, "Selection: Copy Line Down", ["shift-alt-down"], |w, _win, cx| w.edit(EditCmd::CopyLines(true), cx);
    GoToBracket, "Go: Go to Bracket", ["secondary-shift-\\", "secondary-|"], |w, _win, cx| w.edit(EditCmd::GoToBracket, cx);
    // ---- language servers (ui::lsp_view)
    TriggerCompletion, "Edit: Trigger Completion", ["ctrl-space"], |w, _win, cx| w.show_completion(None, cx);
    ShowHover, "Go: Show Hover", ["secondary-k secondary-i"], |w, _win, cx| w.show_hover(cx);
    GoToDefinition, "Go: Go to Definition", ["f12"], |w, _win, cx| w.go_to_definition(cx);
    RestartLanguageServers, "Language Servers: Restart", [], |w, _win, cx| w.lsp_restart(cx);
    // ---- Settings (ui::settings_view)
    OpenSettings, "Preferences: Open Settings", ["secondary-,"], |w, _win, cx| w.show_settings(crate::settings::Page::Settings, cx);
    OpenShortcuts, "Preferences: Keyboard Shortcuts", ["secondary-k secondary-s"], |w, _win, cx| w.show_settings(crate::settings::Page::Shortcuts, cx);
    // ---- AI (ui::ai_view)
    ShowAi, "AI: Open Chat", ["ctrl-shift-i"], |w, _win, cx| w.show_ai(cx);
    AiExplainSelection, "AI: Explain Selection", [], |w, _win, cx| w.ai_explain_selection(cx);
    AiSetKey, "AI: Set API Key", [], |w, _win, cx| w.ai_set_key(cx);
    AiChooseModel, "AI: Choose Model", [], |w, _win, cx| w.ai_choose_model(cx);
    AiNewChat, "AI: New Chat", [], |w, _win, cx| w.ai_new_chat(cx);
    // ---- Remote (ui::remote_view)
    ShowRemote, "View: Show Remote", [], |w, _win, cx| w.show_remote(cx);
    RemoteConnect, "Remote: Connect to Server…", [], |w, _win, cx| { w.show_remote(cx); w.remote_new_connection(false, cx) };
    RemoteSshTerminal, "Remote: Open SSH Terminal", [], |w, _win, cx| w.remote_open_ssh(cx);
    RemoteAttachContainer, "Remote: Attach to Container", [], |w, _win, cx| w.remote_attach_container(cx);
    // ---- Extensions (ui::extensions_view)
    ShowExtensions, "Extensions: Show Extensions", ["secondary-shift-x"], |w, _win, cx| w.show_extensions(crate::extensions::Tab::Installed, cx);
    BrowseMarketplace, "Extensions: Browse Marketplace", [], |w, _win, cx| w.show_extensions(crate::extensions::Tab::Marketplace, cx);
    InstallExtensionFolder, "Extensions: Install from Folder…", [], |w, _win, cx| { w.show_extensions(crate::extensions::Tab::Installed, cx); w.ext_install_from_disk(true, cx) };
    InstallExtensionZip, "Extensions: Install from .zip…", [], |w, _win, cx| { w.show_extensions(crate::extensions::Tab::Installed, cx); w.ext_install_from_disk(false, cx) };
    ReloadExtensions, "Extensions: Reload Extensions", [], |w, _win, cx| w.ext_reload(cx);
    OpenSettingsJson, "Preferences: Open Settings (JSON)", [], |w, _win, cx| w.open_settings_file(cx);
}

/// Resolve the `mac:` / `pc:` / `word-` shorthands; `None` when the binding is for the other platform.
pub fn key_for_platform(key: &str, mac: bool) -> Option<String> {
    let k = match (key.strip_prefix("mac:"), key.strip_prefix("pc:")) {
        (Some(k), _) if mac => k,
        (Some(_), _) => return None,
        (_, Some(_)) if mac => return None,
        (_, Some(k)) => k,
        _ => key,
    };
    let word = if mac { "alt-" } else { "ctrl-" };
    // `secondary-` is spelled out here rather than left to GPUI, which would read it as the host OS's key and make the
    // binding set depend on where it runs instead of on `mac`
    let secondary = if mac { "cmd-" } else { "ctrl-" };
    Some(
        k.split(' ')
            .map(|stroke| {
                let stroke = stroke.strip_prefix("word-").map_or_else(|| stroke.to_string(), |rest| format!("{word}{rest}"));
                stroke.strip_prefix("secondary-").map_or(stroke.clone(), |rest| format!("{secondary}{rest}"))
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// A key string as people read it: `secondary-shift-p` is "Ctrl+Shift+P" (or "⌘⇧P" on macOS).
pub fn pretty_key(key: &str, mac: bool) -> String {
    let Some(k) = key_for_platform(key, mac) else { return String::new() };
    k.split(' ')
        .map(|stroke| {
            let parts: Vec<String> = stroke
                .split('-')
                .map(|p| match (p, mac) {
                    ("secondary" | "cmd", true) => "⌘".into(),
                    ("secondary", false) => "Ctrl".into(),
                    ("ctrl", true) => "⌃".into(),
                    ("alt", true) => "⌥".into(),
                    ("shift", true) => "⇧".into(),
                    (m @ ("ctrl" | "alt" | "shift"), false) => capitalize(m),
                    (other, _) => if other.chars().count() == 1 { other.to_uppercase() } else { capitalize(other) },
                })
                .collect();
            parts.join(if mac { "" } else { "+" })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// All bindings for this platform (`secondary-` resolves to Cmd or Ctrl through the app).
pub fn key_bindings(mac: bool, cx: &App) -> Vec<KeyBinding> {
    let context = KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
    let mut out = vec![];
    for (_, keys, make) in table() {
        for k in keys.iter().filter_map(|k| key_for_platform(k, mac)) {
            out.extend(KeyBinding::load(&k, make(), context.clone(), false, None, cx).ok());
        }
    }
    out
}

/// The commands shown in the palette: (title, first key for this platform, constructor).
pub fn palette(mac: bool) -> Vec<(&'static str, String, fn() -> Box<dyn Action>)> {
    table().into_iter().filter(|(t, _, _)| !t.is_empty()).map(|(t, keys, make)| (t, keys.iter().map(|k| pretty_key(k, mac)).find(|k| !k.is_empty()).unwrap_or_default(), make)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_shorthands() {
        assert_eq!(key_for_platform("mac:cmd-g", true).as_deref(), Some("cmd-g"));
        assert_eq!(key_for_platform("mac:cmd-g", false), None);
        assert_eq!(key_for_platform("pc:ctrl-h", true), None);
        assert_eq!(key_for_platform("pc:ctrl-h", false).as_deref(), Some("ctrl-h"));
        assert_eq!(key_for_platform("secondary-shift-p", true).as_deref(), Some("cmd-shift-p"));
        assert_eq!(key_for_platform("secondary-k secondary-s", false).as_deref(), Some("ctrl-k ctrl-s"));
        assert_eq!(key_for_platform("word-shift-left", true).as_deref(), Some("alt-shift-left"));
        assert_eq!(key_for_platform("word-backspace", false).as_deref(), Some("ctrl-backspace"));
        assert_eq!(key_for_platform("secondary-k secondary-o", true).as_deref(), Some("cmd-k cmd-o"));
    }

    #[test]
    fn pretty_keys() {
        assert_eq!(pretty_key("secondary-shift-p", false), "Ctrl+Shift+P");
        assert_eq!(pretty_key("secondary-shift-p", true), "⌘⇧P");
        assert_eq!(pretty_key("secondary-k secondary-o", false), "Ctrl+K Ctrl+O");
        assert_eq!(pretty_key("alt-c", true), "⌥C");
        assert_eq!(pretty_key("ctrl-tab", true), "⌃Tab");
        assert_eq!(pretty_key("f3", false), "F3");
        assert_eq!(pretty_key("pc:ctrl-h", true), "");
        assert_eq!(capitalize(""), "");
    }

    #[test]
    fn table_is_consistent() {
        let t = table();
        assert!(t.len() > 50);
        let p = palette(false);
        assert!(p.iter().all(|(title, _, _)| !title.is_empty()));
        assert!(p.iter().any(|(title, keys, _)| *title == "View: Command Palette" && keys == "Ctrl+Shift+P"));
        let mut titles: Vec<_> = p.iter().map(|(t, _, _)| *t).collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), p.len(), "palette titles are unique");
    }
}
