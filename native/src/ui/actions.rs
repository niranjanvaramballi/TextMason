//! Every command in one table: the GPUI action, its palette title (empty = not listed), default keys and handler.
//! Key strings use GPUI syntax plus three shorthands resolved per platform by [`key_for_platform`]:
//! `mac:` / `pc:` restrict a binding to macOS or to Windows and Linux, and `word-` is Alt on macOS and Ctrl elsewhere.
use super::find_panel::Scope;
use super::scm_view::Commit;
use super::workbench::Workbench;
use crate::compare::merge::Decision;
use crate::editor::Motion;
use super::text_commands::{Hash, TextOp};
use crate::macros::Times;
use crate::state::{EditCmd, FindToggle, Focus};
use crate::text::tools;
use crate::view::FoldCmd;
use gpui::{Action, App, Context, Div, InteractiveElement, KeyBinding, KeyBindingContextPredicate, Window};
use serde_json::{json, Value};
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
            el $( .on_action(cx.listener(|w: &mut Workbench, _: &$name, window: &mut Window, cx: &mut Context<Workbench>| {
                // ---- macros record commands by their title (ui::macros_view)
                w.command_starts($title);
                let ($wb, $window, $cx) = (&mut *w, &mut *window, &mut *cx);
                $body;
                w.command_ends($title);
            })) )*
        }

        /// Run a command by its palette title, as its key would. False when there is none.
        pub fn run(title: &str, w: &mut Workbench, window: &mut Window, cx: &mut Context<Workbench>) -> bool {
            $(
                if !$title.is_empty() && title == $title {
                    let ($wb, $window, $cx) = (&mut *w, &mut *window, &mut *cx);
                    $body;
                    return true;
                }
            )*
            false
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
    Outdent, "Edit: Outdent", ["shift-tab", "secondary-["], |w, _win, cx| w.edit(EditCmd::Outdent, cx);
    Escape, "", ["escape"], |w, _win, cx| w.edit(EditCmd::Escape, cx);
    Undo, "Edit: Undo", ["secondary-z"], |w, _win, cx| w.edit(EditCmd::Undo, cx);
    Redo, "Edit: Redo", ["secondary-shift-z", "pc:ctrl-y"], |w, _win, cx| w.edit(EditCmd::Redo, cx);
    Copy, "Edit: Copy", ["secondary-c"], |w, _win, cx| w.copy(cx);
    Cut, "Edit: Cut", ["secondary-x"], |w, _win, cx| w.cut(cx);
    Paste, "Edit: Paste", ["secondary-v"], |w, _win, cx| w.paste(cx);
    SelectAll, "Edit: Select All", ["secondary-a"], |w, _win, cx| w.edit(EditCmd::SelectAll, cx);
    SelectNextOccurrence, "Edit: Add Next Occurrence", ["secondary-d"], |w, _win, cx| w.edit(EditCmd::SelectNextOccurrence, cx);
    SelectAllOccurrences, "Edit: Select All Occurrences", ["secondary-shift-l"], |w, _win, cx| w.edit(EditCmd::SelectAllOccurrences, cx);
    AddCursorAbove, "Selection: Add Cursor Above", ["secondary-alt-up", "shift-alt-up"], |w, _win, cx| w.edit(EditCmd::AddCaretAbove, cx);
    AddCursorBelow, "Selection: Add Cursor Below", ["secondary-alt-down", "shift-alt-down"], |w, _win, cx| w.edit(EditCmd::AddCaretBelow, cx);
    DeleteLine, "Edit: Delete Line", ["secondary-shift-k"], |w, _win, cx| w.edit(EditCmd::DeleteLine, cx);
    NewFile, "File: New File", ["secondary-n"], |w, _win, cx| w.new_file(cx);
    OpenFile, "File: Open File…", ["secondary-o"], |w, win, cx| w.open_file_dialog(win, cx);
    OpenFolder, "File: Open Folder…", ["secondary-k secondary-o"], |w, win, cx| w.open_folder_dialog(win, cx);
    Save, "File: Save", ["secondary-s"], |w, win, cx| w.save(false, win, cx);
    SaveAs, "File: Save As…", ["secondary-shift-s"], |w, win, cx| w.save(true, win, cx);
    CloseEditor, "File: Close", ["secondary-w"], |w, win, cx| w.close_active(win, cx);
    NextEditor, "Window: Next Document", ["ctrl-pagedown"], |w, _win, cx| w.cycle_tab(true, cx);
    PreviousEditor, "Window: Previous Document", ["ctrl-pageup"], |w, _win, cx| w.cycle_tab(false, cx);
    CommandPalette, "View: Command Palette…", ["secondary-shift-p", "f1"], |w, _win, cx| w.open_palette(cx);
    ToggleSidebar, "View: Toggle Side Bar", ["secondary-b"], |w, _win, cx| w.toggle_sidebar(cx);
    ToggleTheme, "Preferences: Toggle Light/Dark Theme", [], |w, win, cx| w.toggle_theme(win, cx);
    Find, "Find: Find", ["secondary-f"], |w, _win, cx| w.open_find(false, cx);
    Replace, "Find: Replace", ["pc:ctrl-h", "mac:cmd-alt-f"], |w, _win, cx| w.open_find(true, cx);
    FindNext, "Find: Find Next", ["f3", "mac:cmd-g"], |w, _win, cx| w.find_step(false, cx);
    FindPrevious, "Find: Find Previous", ["shift-f3", "mac:cmd-shift-g"], |w, _win, cx| w.find_step(true, cx);
    ReplaceAll, "Find: Replace All", ["secondary-alt-enter"], |w, _win, cx| w.replace_all(cx);
    ToggleMatchCase, "Find: Toggle Match Case", [], |w, _win, cx| w.toggle_find_option(FindToggle::Case, cx);
    ToggleWholeWord, "Find: Toggle Whole Word", ["alt-w"], |w, _win, cx| w.toggle_find_option(FindToggle::Word, cx);
    ToggleRegex, "Find: Toggle Regular Expression", ["alt-r"], |w, _win, cx| w.toggle_find_option(FindToggle::Regex, cx);
    Quit, "File: Exit", ["secondary-q"], |w, win, cx| w.quit(win, cx);
    // ---- Find in Files, Go to File, Run and Debug (ui::search_view, ui::debug_view)
    QuickOpen, "Go: Quick Open…", ["secondary-p"], |w, win, cx| w.open_quick_open(win, cx);
    FindInFiles, "Search: Find in Files…", ["secondary-shift-f"], |w, win, cx| w.show_search(false, win, cx);
    ReplaceInFiles, "Search: Replace in Files…", ["secondary-shift-h"], |w, win, cx| w.show_search(true, win, cx);
    ReplaceAllInFiles, "Search: Replace All in Files", [], |w, win, cx| w.search_replace_all(win, cx);
    CancelSearch, "Search: Cancel Search", [], |w, _win, cx| w.cancel_search(cx);
    ShowRunAndDebug, "View: Run and Debug View", [], |w, _win, cx| w.show_debug(cx);
    DebugStart, "Debug: Start Debugging", [], |w, _win, cx| w.debug_start(None, cx);
    DebugSelectAndStart, "Debug: Select and Start Debugging…", [], |w, _win, cx| w.debug_select_and_start(cx);
    DebugContinue, "Debug: Continue / Pause", ["f5"], |w, _win, cx| w.debug_continue(cx);
    DebugStop, "Debug: Stop Debugging", ["shift-f5"], |w, _win, cx| w.debug_stop(cx);
    DebugRestart, "Debug: Restart Debugging", ["secondary-shift-f5"], |w, _win, cx| w.debug_restart(cx);
    DebugPause, "Debug: Pause", ["f6"], |w, _win, cx| w.debug_pause(cx);
    DebugStepOver, "Debug: Step Over", ["f10"], |w, _win, cx| w.debug_step("next", cx);
    DebugStepInto, "Debug: Step Into", ["f11"], |w, win, cx| if w.state.debug.stopped_thread().is_some() { w.debug_step("stepIn", cx) } else { win.toggle_fullscreen() };
    DebugStepOut, "Debug: Step Out", ["shift-f11"], |w, _win, cx| w.debug_step("stepOut", cx);
    ToggleBreakpoint, "Debug: Toggle Breakpoint", ["f9"], |w, _win, cx| w.toggle_breakpoint_at_caret(cx);
    // ---- more of Run and Debug (ui::debug_tools)
    EditBreakpoint, "Debug: Edit Breakpoint…", [], |w, _win, cx| w.debug_edit_breakpoint(None, cx);
    AddFunctionBreakpoint, "Debug: Add Function Breakpoint…", [], |w, _win, cx| w.debug_ask_function_breakpoint(cx);
    RemoveAllBreakpoints, "Debug: Remove All Breakpoints", [], |w, _win, cx| w.debug_remove_all_breakpoints(cx);
    OpenLaunchJson, "Debug: Open launch.json", [], |w, _win, cx| w.debug_open_launch(cx);
    AddConfiguration, "Debug: Create Launch Configuration…", [], |w, _win, cx| w.debug_add_configuration(cx);
    AddWatch, "Debug: Add Watch Expression…", [], |w, _win, cx| w.debug_ask_watch(cx);
    DebugEvaluate, "Debug: Evaluate in Debug Console…", [], |w, _win, cx| w.debug_ask_evaluate(cx);
    ToggleDebugConsole, "View: Debug Console", ["secondary-shift-y"], |w, _win, cx| { w.state.debug.console_open = !w.state.debug.console_open; cx.notify() };
    // ---- hex view and Markdown preview (ui::hex_pane, ui::preview_pane)
    ToggleHex, "View: Hex View", ["secondary-k h"], |w, _win, cx| w.toggle_hex(cx);
    TogglePreview, "View: Markdown / HTML Preview", ["secondary-k p"], |w, _win, cx| w.toggle_preview(cx);
    // ---- Terminal and Source Control (ui::terminal_view, ui::scm_view)
    ToggleTerminal, "View: Toggle Terminal", ["ctrl-`"], |w, win, cx| w.toggle_terminal(win, cx);
    NewTerminal, "Terminal: New Terminal", ["ctrl-shift-`"], |w, win, cx| w.new_terminal(win, cx);
    NewTerminalWithShell, "Terminal: New Terminal with Shell…", [], |w, win, cx| w.new_terminal_with_shell(win, cx);
    KillTerminal, "Terminal: Kill the Active Terminal", [], |w, win, cx| w.kill_terminal(win, cx);
    ClearTerminal, "Terminal: Clear", [], |w, _win, cx| w.clear_terminal(cx);
    ShowScm, "View: Show Source Control", ["ctrl-shift-g"], |w, _win, cx| w.show_scm(cx);
    GitRefresh, "Git: Refresh Status", [], |w, _win, cx| w.git_refresh(cx);
    GitCommit, "Git: Commit", [], |w, win, cx| w.git_commit(Commit::default(), win, cx);
    GitCommitPush, "Git: Commit & Push", [], |w, win, cx| w.git_commit(Commit { push: true, ..Default::default() }, win, cx);
    GitCommitAll, "Git: Commit All", [], |w, win, cx| w.git_commit(Commit { all: true, ..Default::default() }, win, cx);
    GitCommitAmend, "Git: Commit (Amend)", [], |w, win, cx| w.git_commit(Commit { amend: true, ..Default::default() }, win, cx);
    GitLocate, "Git: Locate Git Executable…", [], |w, _win, cx| w.git_locate(cx);
    // ---- the other Git commands (ui::git_view, ui::merge_view)
    GitCompareHead, "Git: Compare with HEAD", [], |w, _win, cx| w.git_compare_head(false, cx);
    GitCompareStaged, "Git: Compare Staged with HEAD", [], |w, _win, cx| w.git_compare_head(true, cx);
    GitFileHistory, "Git: File History…", [], |w, _win, cx| w.git_file_history(cx);
    GitCompareCommits, "Git: Compare Commits…", [], |w, _win, cx| w.git_compare_commits(cx);
    GitCompareBranches, "Git: Compare Branches…", [], |w, _win, cx| w.git_compare_branches(cx);
    GitStageFile, "Git: Stage Current File", [], |w, _win, cx| w.git_stage_file(true, cx);
    GitUnstageFile, "Git: Unstage Current File", [], |w, _win, cx| w.git_stage_file(false, cx);
    GitResolveConflict, "Git: Resolve Conflict in Merge View", [], |w, _win, cx| w.git_resolve_conflict(None, cx);
    GitDiscardFile, "Git: Discard Changes in Current File…", [], |w, _win, cx| w.git_discard_file(cx);
    GitToggleBlame, "Git: Toggle Blame Annotations", [], |w, _win, cx| w.git_toggle_blame(cx);
    GitShowGraph, "Git: Show History (Graph)", [], |w, _win, cx| w.git_show_graph(cx);
    GitFetch, "Git: Fetch", [], |w, _win, cx| w.git_fetch(false, cx);
    GitFetchAll, "Git: Fetch All (Prune)", [], |w, _win, cx| w.git_fetch(true, cx);
    GitPull, "Git: Pull", [], |w, _win, cx| w.git_pull(false, cx);
    GitPullRebase, "Git: Pull (Rebase)", [], |w, _win, cx| w.git_pull(true, cx);
    GitPush, "Git: Push", [], |w, _win, cx| w.git_push(false, cx);
    GitSync, "Git: Sync (Pull then Push)", [], |w, _win, cx| w.git_sync(cx);
    GitPublish, "Git: Publish Branch", [], |w, _win, cx| w.git_push(true, cx);
    GitForcePush, "Git: Push (Force with Lease)…", [], |w, _win, cx| w.git_force_push(cx);
    GitCheckout, "Git: Switch Branch / Checkout…", [], |w, _win, cx| w.git_checkout(None, cx);
    GitCreateBranch, "Git: Create Branch…", [], |w, _win, cx| w.git_new_branch(None, false, cx);
    GitCreateBranchFrom, "Git: Create Branch From…", [], |w, _win, cx| w.git_new_branch(None, true, cx);
    GitRenameBranch, "Git: Rename Branch…", [], |w, _win, cx| w.git_rename_branch(cx);
    GitDeleteBranch, "Git: Delete Branch…", [], |w, _win, cx| w.git_delete_branch(cx);
    GitMerge, "Git: Merge Branch into Current…", [], |w, _win, cx| w.git_merge(cx);
    GitRebase, "Git: Rebase Current Branch onto…", [], |w, _win, cx| w.git_rebase(cx);
    GitRebaseInteractive, "Git: Interactive Rebase…", [], |w, _win, cx| w.git_rebase_interactive(None, cx);
    GitCherryPick, "Git: Cherry-Pick…", [], |w, _win, cx| w.git_cherry_pick(None, cx);
    GitRevert, "Git: Revert Commit…", [], |w, _win, cx| w.git_revert(None, cx);
    GitReset, "Git: Reset Current Branch…", [], |w, _win, cx| w.git_reset(None, cx);
    GitContinue, "Git: Continue", [], |w, _win, cx| w.git_sequencer("continue", cx);
    GitSkip, "Git: Skip", [], |w, _win, cx| w.git_sequencer("skip", cx);
    GitAbort, "Git: Abort", [], |w, _win, cx| w.git_sequencer("abort", cx);
    GitStash, "Git: Stash…", [], |w, _win, cx| w.git_stash(cx);
    GitStashApply, "Git: Apply Stash…", [], |w, _win, cx| w.git_stash_apply(None, false, cx);
    GitStashPop, "Git: Pop Stash…", [], |w, _win, cx| w.git_stash_apply(None, true, cx);
    GitStashShow, "Git: Show Stash…", [], |w, _win, cx| w.git_stash_show(None, cx);
    GitStashDrop, "Git: Drop Stash…", [], |w, _win, cx| w.git_stash_drop(None, cx);
    GitCreateTag, "Git: Create Tag…", [], |w, _win, cx| w.git_create_tag(None, cx);
    GitDeleteTag, "Git: Delete Tag…", [], |w, _win, cx| w.git_delete_tag(cx);
    GitPushTag, "Git: Push Tag…", [], |w, _win, cx| w.git_push_tag(cx);
    GitAddRemote, "Git: Add Remote…", [], |w, _win, cx| w.git_add_remote(cx);
    GitRenameRemote, "Git: Rename Remote…", [], |w, _win, cx| w.git_rename_remote(cx);
    GitRemoveRemote, "Git: Remove Remote…", [], |w, _win, cx| w.git_remove_remote(cx);
    GitClean, "Git: Delete Untracked Files…", [], |w, _win, cx| w.git_clean(cx);
    GitClone, "Git: Clone…", [], |w, _win, cx| w.git_clone(cx);
    GitInit, "Git: Initialize Repository…", [], |w, _win, cx| w.git_init(cx);
    GitRunCommand, "Git: Run Git Command…", [], |w, _win, cx| w.git_run_command(cx);
    GitVersion, "Git: Show Git Version", [], |w, _win, cx| w.git_version(cx);
    // ---- Explorer and encodings (ui::explorer_view, ui::lifecycle)
    FocusExplorer, "View: Explorer", ["secondary-shift-e"], |w, _win, cx| w.focus_explorer(cx);
    ExplorerNewFile, "Explorer: New File…", [], |w, _win, cx| w.new_entry(false, None, cx);
    ExplorerNewFolder, "Explorer: New Folder…", [], |w, _win, cx| w.new_entry(true, None, cx);
    ExplorerRename, "File: Rename…", [], |w, _win, cx| w.rename_entry(None, cx);
    // F2 is asked from the last of these to the first: a symbol, the selected file, the next bookmark
    NextBookmark, "Bookmarks: Next Bookmark", ["f2"], |w, _win, cx| w.step_bookmark(true, cx);
    RenameSelected, "", ["f2"], |w, _win, cx| if w.state.focus == Focus::Explorer { w.rename_entry(None, cx) } else { cx.propagate() };
    ExplorerRefresh, "Explorer: Refresh", [], |w, _win, cx| w.refresh_explorer(cx);
    ReopenWithEncoding, "File: Reopen with Encoding…", [], |w, _win, cx| w.pick_encoding(false, cx);
    SaveWithEncoding, "File: Save with Encoding…", [], |w, _win, cx| w.pick_encoding(true, cx);
    // ---- word wrap, folding and line commands (crate::view, ui::editor_mouse)
    ToggleWordWrap, "View: Word Wrap", ["alt-z"], |w, _win, cx| w.toggle_wrap(cx);
    Fold, "Fold: Fold", ["pc:ctrl-shift-[", "pc:ctrl-{", "mac:cmd-alt-["], |w, _win, cx| w.fold(FoldCmd::Fold, cx);
    Unfold, "Fold: Unfold", ["pc:ctrl-shift-]", "pc:ctrl-}", "mac:cmd-alt-]"], |w, _win, cx| w.fold(FoldCmd::Unfold, cx);
    ToggleFold, "Fold: Toggle Fold", [], |w, _win, cx| w.fold(FoldCmd::Toggle, cx);
    FoldAll, "Fold: Fold All", ["secondary-k secondary-0"], |w, _win, cx| w.fold(FoldCmd::FoldAll, cx);
    UnfoldAll, "Fold: Unfold All", ["secondary-k secondary-j"], |w, _win, cx| w.fold(FoldCmd::UnfoldAll, cx);
    ToggleComment, "Edit: Toggle Line Comment", ["secondary-/"], |w, _win, cx| w.edit(EditCmd::ToggleComment, cx);
    MoveLineUp, "Line: Move Line Up", ["alt-up", "pc:ctrl-shift-up"], |w, _win, cx| w.edit(EditCmd::MoveLines(false), cx);
    MoveLineDown, "Line: Move Line Down", ["alt-down", "pc:ctrl-shift-down"], |w, _win, cx| w.edit(EditCmd::MoveLines(true), cx);
    CopyLineUp, "Selection: Copy Line Up", [], |w, _win, cx| w.edit(EditCmd::CopyLines(false), cx);
    CopyLineDown, "Selection: Copy Line Down", [], |w, _win, cx| w.edit(EditCmd::CopyLines(true), cx);
    GoToBracket, "Search: Go to Matching Bracket", ["secondary-shift-\\", "secondary-|"], |w, _win, cx| w.edit(EditCmd::GoToBracket, cx);
    // ---- language servers (ui::lsp_view)
    TriggerCompletion, "Edit: Trigger Completion", ["ctrl-space"], |w, _win, cx| w.show_completion(None, cx);
    ShowHover, "Go: Show Hover", ["secondary-k secondary-i"], |w, _win, cx| w.show_hover(cx);
    GoToDefinition, "Go: Go to Definition", ["f12"], |w, _win, cx| w.go_to_definition(cx);
    PeekDefinition, "Go: Peek Definition", ["alt-f12"], |w, _win, cx| w.find_definitions(true, cx);
    RestartLanguageServers, "Language Servers: Restart", [], |w, _win, cx| w.lsp_restart(cx);
    // ---- more of what language servers do (ui::lsp_actions)
    RenameSymbol, "Language Servers: Rename Symbol", ["f2"], |w, _win, cx| w.rename_symbol(cx);
    FindReferences, "Language Servers: Find All References", ["shift-f12"], |w, _win, cx| w.find_references(cx);
    GoToDeclaration, "Go: Go to Declaration", [], |w, _win, cx| w.go_to_place("textDocument/declaration", "declarationProvider", "declaration", cx);
    GoToTypeDefinition, "Go: Go to Type Definition", [], |w, _win, cx| w.go_to_place("textDocument/typeDefinition", "typeDefinitionProvider", "type definition", cx);
    GoToImplementation, "Go: Go to Implementation", ["secondary-f12"], |w, _win, cx| w.go_to_place("textDocument/implementation", "implementationProvider", "implementation", cx);
    GoToWorkspaceSymbol, "Language Servers: Go to Symbol in Workspace…", [], |w, _win, cx| w.workspace_symbol(cx);
    FormatDocument, "Language: Format Document", ["shift-alt-f"], |w, _win, cx| w.format_document(cx);
    FormatSelection, "Language: Format Selection", ["secondary-k secondary-f"], |w, _win, cx| w.format_selection(cx);
    CodeActions, "Edit: Code Actions…", ["secondary-."], |w, _win, cx| w.show_code_actions(cx);
    SignatureHelp, "Edit: Show Parameter Hints", ["ctrl-shift-space"], |w, _win, cx| w.show_signature(None, cx);
    ShowProblems, "Language Servers: Show Problems", [], |w, _win, cx| w.show_problems(cx);
    ShowLspLog, "Language Servers: Show Log", [], |w, _win, cx| w.show_lsp_log(cx);
    ServerActions, "Language Servers: Restart / Stop Server…", [], |w, _win, cx| w.server_actions(cx);
    ListServers, "Language Servers: List Language Servers…", [], |w, _win, cx| w.list_servers(cx);
    // ---- Compare (ui::compare_view)
    CompareTwo, "Compare: Compare Two Documents…", ["secondary-k c"], |w, _win, cx| w.compare_two(cx);
    CompareWithSaved, "Compare: Compare with Saved", ["secondary-k d"], |w, _win, cx| w.compare_with_saved(cx);
    CompareWithClipboard, "Compare: Compare Clipboard with Document", [], |w, _win, cx| w.compare_with_clipboard(cx);
    CompareSelections, "Compare: Compare Selections", [], |w, _win, cx| w.compare_selections(cx);
    CompareFolders, "Compare: Compare Folders…", [], |w, _win, cx| w.compare_folders(None, cx);
    CompareBinary, "Compare: Compare Binary Files…", [], |w, _win, cx| w.compare_binary(None, cx);
    NextDifference, "Compare: Next Difference", ["f7"], |w, _win, cx| w.compare_step(true, cx);
    PreviousDifference, "Compare: Previous Difference", ["shift-f7"], |w, _win, cx| w.compare_step(false, cx);
    ExportComparison, "Compare: Export Comparison Report…", [], |w, _win, cx| w.compare_export(cx);
    // ---- Merge (ui::merge_view)
    MergeTwoFiles, "Merge: Merge Two Files…", [], |w, _win, cx| w.merge_files(false, cx);
    MergeThreeFiles, "Merge: Merge Three Files (with Base)…", [], |w, _win, cx| w.merge_files(true, cx);
    MergeResolveMarkers, "Merge: Resolve Conflict Markers in Merge View", [], |w, _win, cx| w.merge_resolve_markers(cx);
    MergeStripMarkers, "Merge: Remove Conflict Markers…", [], |w, _win, cx| w.merge_strip_markers(cx);
    MergeAcceptLeft, "Merge: Accept Left", [], |w, _win, cx| w.merge_decide(Decision::Left, cx);
    MergeAcceptRight, "Merge: Accept Right", [], |w, _win, cx| w.merge_decide(Decision::Right, cx);
    MergeAcceptBoth, "Merge: Accept Both", [], |w, _win, cx| w.merge_decide(Decision::Both, cx);
    MergeReject, "Merge: Reject Change", [], |w, _win, cx| w.merge_decide(Decision::Base, cx);
    MergeEditBlock, "Merge: Edit Block…", [], |w, _win, cx| w.merge_edit_block(cx);
    MergeNextConflict, "Merge: Next Conflict", [], |w, _win, cx| w.merge_go(true, true, cx);
    MergePreviousConflict, "Merge: Previous Conflict", [], |w, _win, cx| w.merge_go(false, true, cx);
    MergeNextChange, "Merge: Next Change", [], |w, _win, cx| w.merge_go(true, false, cx);
    MergePreviousChange, "Merge: Previous Change", [], |w, _win, cx| w.merge_go(false, false, cx);
    MergeAllLeft, "Merge: Accept All Left", [], |w, _win, cx| w.merge_decide_all(Decision::Left, cx);
    MergeAllRight, "Merge: Accept All Right", [], |w, _win, cx| w.merge_decide_all(Decision::Right, cx);
    MergeRejectAll, "Merge: Reject All", [], |w, _win, cx| w.merge_decide_all(Decision::Base, cx);
    MergeUndo, "Merge: Undo Decision", [], |w, _win, cx| w.merge_undo(cx);
    MergeSummary, "Merge: Summary Report", [], |w, _win, cx| w.merge_summary(cx);
    MergeSave, "Merge: Save Result", [], |w, _win, cx| w.merge_save(cx);
    // ---- Settings (ui::settings_view)
    OpenSettings, "Preferences: Settings", ["secondary-,"], |w, _win, cx| w.show_settings(crate::settings::Page::Settings, cx);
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
    // ---- running extensions (ui::ext_host)
    EnableExtension, "Extensions: Enable Extension…", [], |w, _win, cx| w.ext_manage("Enable", cx);
    DisableExtension, "Extensions: Disable Extension…", [], |w, _win, cx| w.ext_manage("Disable", cx);
    UninstallExtension, "Extensions: Uninstall Extension…", [], |w, _win, cx| w.ext_manage("Uninstall", cx);
    ShowExtensionOutput, "Extensions: Show Extension Output", [], |w, _win, cx| w.ext_show_output(None, cx);
    ExtensionTheme, "Extensions: Color Theme from Extension…", [], |w, _win, cx| w.ext_choose_theme(cx);
    ReloadExtensions, "Extensions: Reload Extensions", [], |w, _win, cx| w.ext_reload(cx);
    OpenSettingsJson, "Preferences: Open Settings (JSON)", [], |w, _win, cx| w.open_settings_file(cx);
    // ---- files and session (ui::files)
    NewFromTemplate, "File: New from Template…", ["secondary-k n"], |w, _win, cx| w.new_from_template(cx);
    OpenRecent, "File: Open Recent…", [], |w, _win, cx| w.open_recent(cx);
    ClearRecent, "File: Clear Recent Files", [], |w, _win, cx| w.clear_recent(cx);
    ReopenClosed, "File: Reopen Closed File", ["secondary-shift-t"], |w, _win, cx| w.reopen_closed(cx);
    SaveAll, "File: Save All", ["secondary-k s"], |w, _win, cx| w.save_all(cx);
    RevertFile, "File: Revert File", [], |w, _win, cx| w.revert(cx);
    ToggleReadOnly, "File: Toggle Read-Only", [], |w, _win, cx| w.toggle_read_only(cx);
    FileProperties, "File: File Properties", [], |w, _win, cx| w.file_properties(cx);
    CloseAll, "File: Close All", ["secondary-k secondary-w"], |w, _win, cx| w.close_many(false, cx);
    CloseOthers, "File: Close Others", [], |w, _win, cx| w.close_many(true, cx);
    CloseFolder, "File: Close Folder", [], |w, _win, cx| w.close_folder(cx);
    ChangeEol, "Language: Change End of Line…", [], |w, _win, cx| w.change_eol(cx);
    ChangeIndent, "Language: Change Indentation…", [], |w, _win, cx| w.change_indent(cx);
    // ---- Edit menu (crate::editor::commands, ui::text_commands, ui::clips)
    UndoToSave, "Edit: Undo to Last Save", [], |w, _win, cx| w.change(cx, |d| d.model.undo_to_saved());
    PasteFromHistory, "Edit: Paste from History…", ["secondary-shift-v"], |w, _win, cx| w.paste_from_history(cx);
    DuplicateLine, "Line: Duplicate Line/Selection", ["secondary-shift-d"], |w, _win, cx| w.change(cx, |d| d.model.duplicate());
    JoinLines, "Line: Join Lines", ["secondary-shift-j"], |w, _win, cx| w.join_lines(cx);
    JoinLinesWithSpaces, "Line: Join Lines with Spaces", [], |w, _win, cx| w.text_op(TextOp::JoinWithSpaces, cx);
    SplitLines, "Line: Split Lines at Width…", [], |w, _win, cx| w.split_lines(cx);
    InsertLineAbove, "Line: Insert Line Above", ["secondary-shift-enter"], |w, win, cx| w.insert_line(false, win, cx);
    InsertLineBelow, "Line: Insert Line Below", ["secondary-enter"], |w, win, cx| w.insert_line(true, win, cx);
    TransposeLetters, "Line: Transpose Letters", [], |w, _win, cx| w.change(cx, |d| d.model.transpose_on_lines(tools::transpose_chars));
    TransposeChars, "Transpose: Characters", ["secondary-t"], |w, _win, cx| w.change(cx, |d| d.model.transpose_on_lines(tools::transpose_chars));
    TransposeWords, "Transpose: Words", ["secondary-k secondary-t"], |w, _win, cx| w.change(cx, |d| d.model.transpose_on_lines(tools::transpose_words));
    TransposeLines, "Transpose: Lines", ["secondary-k secondary-l"], |w, _win, cx| w.change(cx, |d| d.model.transpose_lines());
    Reflow, "Paragraph: Reflow to Wrap Column", ["secondary-k secondary-p"], |w, _win, cx| w.reflow(cx);
    JoinParagraphs, "Paragraph: Join Lines of Each Paragraph", [], |w, _win, cx| w.join_paragraphs(cx);
    Upper, "Case: UPPERCASE", ["secondary-shift-u"], |w, _win, cx| w.text_op(TextOp::Upper, cx);
    Lower, "Case: lowercase", ["secondary-u"], |w, _win, cx| w.text_op(TextOp::Lower, cx);
    TitleCase, "Case: Title Case", [], |w, _win, cx| w.text_op(TextOp::Title, cx);
    SentenceCase, "Case: Sentence case", [], |w, _win, cx| w.text_op(TextOp::Sentence, cx);
    InvertCase, "Case: iNVERT cASE", [], |w, _win, cx| w.text_op(TextOp::Invert, cx);
    IndentLines, "Edit: Indent", ["secondary-]"], |w, _win, cx| w.change(cx, |d| d.model.indent_lines());
    TabsToSpaces, "Whitespace: Tabs to Spaces", [], |w, _win, cx| w.text_op(TextOp::TabsToSpaces, cx);
    SpacesToTabs, "Whitespace: Leading Spaces to Tabs", [], |w, _win, cx| w.text_op(TextOp::SpacesToTabs, cx);
    TrimTrailing, "Whitespace: Trim Trailing Whitespace", [], |w, _win, cx| w.text_op(TextOp::TrimTrailing, cx);
    TrimLeading, "Whitespace: Trim Leading Whitespace", [], |w, _win, cx| w.text_op(TextOp::TrimLeading, cx);
    TrimBoth, "Whitespace: Trim Both", [], |w, _win, cx| w.text_op(TextOp::TrimBoth, cx);
    ToggleBlockComment, "Edit: Toggle Block Comment", ["shift-alt-a"], |w, _win, cx| w.toggle_block_comment(cx);
    InsertDateTime, "Insert: Date/Time", ["secondary-k t"], |w, _win, cx| w.insert_date_time(cx);
    InsertFile, "Insert: File Contents…", [], |w, _win, cx| w.insert_file(cx);
    InsertCharacter, "Insert: Special Character…", [], |w, _win, cx| w.insert_character(cx);
    // Alt+C belongs to the find bar while its fields have the keyboard
    ColumnEditor, "Insert: Column Editor…", ["alt-c"], |w, _win, cx| if matches!(w.state.focus, Focus::Find | Focus::Replace) { w.toggle_find_option(FindToggle::Case, cx) } else { w.column_editor(cx) };
    ToggleBlockSelect, "Edit: Block Select Mode", ["shift-alt-b"], |w, _win, cx| w.toggle_block_select(cx);
    ToggleOvertype, "Edit: Toggle Overtype", ["insert"], |w, _win, cx| { w.state.look.overtype = !w.state.look.overtype; cx.notify() };
    SelectLine, "Selection: Select Line", ["secondary-l"], |w, _win, cx| w.change(cx, |d| d.model.select_lines());
    // ---- Text menu (ui::text_commands)
    SortDialog, "Text: Sort Lines…", ["secondary-k secondary-shift-s"], |w, _win, cx| w.sort_dialog(cx);
    SortAscending, "Text: Sort Ascending", [], |w, _win, cx| w.text_op(TextOp::SortAscending, cx);
    SortDescending, "Text: Sort Descending", [], |w, _win, cx| w.text_op(TextOp::SortDescending, cx);
    RemoveDuplicates, "Text: Remove Duplicate Lines", [], |w, _win, cx| w.text_op(TextOp::RemoveDuplicates, cx);
    RemoveConsecutive, "Text: Remove Consecutive Duplicates", [], |w, _win, cx| w.text_op(TextOp::RemoveConsecutiveDuplicates, cx);
    DeleteBlankLines, "Text: Delete Blank Lines", [], |w, _win, cx| w.text_op(TextOp::DeleteBlankLines, cx);
    ReverseLines, "Text: Reverse Lines", [], |w, _win, cx| w.text_op(TextOp::Reverse, cx);
    ShuffleLines, "Text: Shuffle Lines", [], |w, _win, cx| w.text_op(TextOp::Shuffle, cx);
    AlignOn, "Text: Align on…", [], |w, _win, cx| w.align_lines(cx);
    Base64Encode, "Encode / Decode: Base64 Encode", [], |w, _win, cx| w.text_op(TextOp::Base64Encode, cx);
    Base64Decode, "Encode / Decode: Base64 Decode", [], |w, _win, cx| w.text_op(TextOp::Base64Decode, cx);
    UrlEncode, "Encode / Decode: URL Encode (full)", [], |w, _win, cx| w.text_op(TextOp::UrlEncodeFull, cx);
    UrlEncodeSelective, "Encode / Decode: URL Encode (selective)", [], |w, _win, cx| w.text_op(TextOp::UrlEncodeSelective, cx);
    UrlDecode, "Encode / Decode: URL Decode", [], |w, _win, cx| w.text_op(TextOp::UrlDecode, cx);
    HtmlEncode, "Encode / Decode: HTML Entity Encode", [], |w, _win, cx| w.text_op(TextOp::HtmlEncode, cx);
    HtmlDecode, "Encode / Decode: HTML Entity Decode", [], |w, _win, cx| w.text_op(TextOp::HtmlDecode, cx);
    JsonEscape, "Encode / Decode: JSON Escape", [], |w, _win, cx| w.text_op(TextOp::JsonEscape, cx);
    JsonUnescape, "Encode / Decode: JSON Unescape", [], |w, _win, cx| w.text_op(TextOp::JsonUnescape, cx);
    JsonPretty, "Format: JSON Pretty Print", [], |w, _win, cx| w.text_op(TextOp::JsonPretty, cx);
    JsonMinify, "Format: JSON Minify", [], |w, _win, cx| w.text_op(TextOp::JsonMinify, cx);
    XmlPretty, "Format: XML Pretty Print", [], |w, _win, cx| w.text_op(TextOp::XmlPretty, cx);
    SqlFormat, "Format: Format SQL", [], |w, _win, cx| w.text_op(TextOp::SqlFormat, cx);
    ValidateJson, "Format: Validate JSON", [], |w, _win, cx| w.validate(true, cx);
    ValidateXml, "Format: Validate XML", [], |w, _win, cx| w.validate(false, cx);
    JsonToXml, "Convert: JSON to XML", [], |w, _win, cx| w.convert_to_new(true, cx);
    XmlToJson, "Convert: XML to JSON", [], |w, _win, cx| w.convert_to_new(false, cx);
    ConvertTimestamp, "Convert: Unix Timestamp ↔ Date", [], |w, _win, cx| w.convert_timestamp(cx);
    InsertUuid, "Convert: Insert UUID", [], |w, _win, cx| w.insert_uuid(cx);
    HashMd5, "Hash to Clipboard: MD5", [], |w, _win, cx| w.hash_to_clipboard(Hash::Md5, cx);
    HashSha1, "Hash to Clipboard: SHA-1", [], |w, _win, cx| w.hash_to_clipboard(Hash::Sha1, cx);
    HashSha256, "Hash to Clipboard: SHA-256", [], |w, _win, cx| w.hash_to_clipboard(Hash::Sha256, cx);
    // ---- Search menu (ui::find_panel, ui::navigate); the next bookmark is with File: Rename…
    AdvancedFind, "Search: Advanced Find / Replace…", ["secondary-k f"], |w, _win, cx| w.open_advanced_find(Scope::Document, cx);
    FindInOpen, "Search: Find in All Open Documents", [], |w, _win, cx| w.open_advanced_find(Scope::AllOpen, cx);
    GoToLine, "Search: Go to Line…", ["ctrl-g"], |w, _win, cx| w.go_to_line(cx);
    GoToSymbol, "Search: Go to Symbol in File…", ["secondary-k o"], |w, _win, cx| w.go_to_symbol(cx);
    NavigateBack, "Search: Navigate Back", ["pc:alt-left", "mac:ctrl--"], |w, _win, cx| w.navigate(false, cx);
    NavigateForward, "Search: Navigate Forward", ["pc:alt-right", "mac:ctrl-shift--"], |w, _win, cx| w.navigate(true, cx);
    LastEdit, "Search: Go to Last Edit Location", ["secondary-k secondary-q"], |w, _win, cx| w.go_to_last_edit(cx);
    ToggleBookmark, "Bookmarks: Toggle Bookmark", ["secondary-f2"], |w, _win, cx| w.toggle_bookmarks(cx);
    PreviousBookmark, "Bookmarks: Previous Bookmark", ["shift-f2"], |w, _win, cx| w.step_bookmark(false, cx);
    ClearBookmarks, "Bookmarks: Clear Bookmarks", ["secondary-shift-f2"], |w, _win, cx| w.clear_bookmarks(cx);
    BookmarkMatching, "Bookmarks: Bookmark Lines Matching…", [], |w, _win, cx| w.bookmark_matching(cx);
    InvertBookmarks, "Bookmarks: Inverse Bookmarks", [], |w, _win, cx| w.invert_bookmarks(cx);
    CopyBookmarked, "Bookmarks: Copy Bookmarked Lines", [], |w, _win, cx| { w.copy_bookmarked(cx); };
    CutBookmarked, "Bookmarks: Cut Bookmarked Lines", [], |w, _win, cx| w.cut_bookmarked(cx);
    DeleteBookmarked, "Bookmarks: Delete Bookmarked Lines", [], |w, _win, cx| w.delete_bookmarked(false, cx);
    DeleteUnmarked, "Bookmarks: Delete Unmarked Lines", [], |w, _win, cx| w.delete_bookmarked(true, cx);
    // ---- View and Window menus (ui::view_commands, ui::side_views, ui::clips, ui::macros_view)
    SwitchDocument, "View: Switch Document…", ["ctrl-tab"], |w, _win, cx| w.switch_document(false, cx);
    SwitchDocumentBack, "View: Switch Document (backwards)…", ["ctrl-shift-tab"], |w, _win, cx| w.switch_document(true, cx);
    TogglePanel, "View: Toggle Panel", ["secondary-j"], |w, win, cx| w.toggle_panel(win, cx);
    ToggleStatusBar, "View: Toggle Status Bar", [], |w, _win, cx| w.toggle_view_setting("workbench.statusBar.visible", json!(false), json!(true), cx);
    ShowSearchView, "View: Search", [], |w, win, cx| w.show_search(false, win, cx);
    ShowOutline, "View: Outline / Function List", ["secondary-shift-o"], |w, _win, cx| w.show_outline(cx);
    ShowClips, "View: Clip Library", ["secondary-k l"], |w, _win, cx| w.show_clips(cx);
    ShowMacros, "View: Macros & Tools", [], |w, _win, cx| w.show_macros(cx);
    SplitEditor, "View: Split Editor", ["secondary-\\"], |w, _win, cx| w.split_editor(cx);
    JoinGroups, "View: Join Editor Groups", [], |w, _win, cx| w.join_groups(cx);
    SplitOrientation, "View: Toggle Split Orientation", [], |w, _win, cx| w.toggle_split_orientation(cx);
    CloneToOther, "View: Clone Document to Other Group", ["secondary-k v"], |w, _win, cx| w.clone_to_other_group(cx);
    MoveToOther, "View: Move Document to Other Group", [], |w, _win, cx| w.move_to_other_group(cx);
    FocusOther, "Window: Focus Other Group", ["secondary-k secondary-right"], |w, _win, cx| w.focus_other_group(cx);
    Minimize, "Window: Minimize", [], |_w, win, _cx| win.minimize_window();
    SyncScroll, "View: Synchronized Scrolling", ["secondary-k y"], |w, _win, cx| w.toggle_sync_scroll(cx);
    ToggleSpelling, "View: Spell Check", [], |w, _win, cx| w.toggle_view_setting("spell.enabled", json!(false), json!(true), cx);
    ToggleWhitespace, "View: Show Whitespace", [], |w, _win, cx| w.toggle_view_setting("editor.renderWhitespace", json!("all"), json!("none"), cx);
    ToggleShowEol, "View: Show End of Line", [], |w, _win, cx| w.toggle_view_setting("editor.showEol", json!(true), json!(false), cx);
    ToggleGuides, "View: Indent Guides", [], |w, _win, cx| w.toggle_view_setting("editor.guides.indentation", json!(true), json!(false), cx);
    ToggleLineNumbers, "View: Line Numbers", [], |w, _win, cx| w.toggle_view_setting("editor.lineNumbers", json!("on"), json!("off"), cx);
    ToggleMinimap, "View: Minimap / Document Map", [], |w, _win, cx| w.toggle_view_setting("editor.minimap", json!(true), json!(false), cx);
    ToggleBreadcrumbs, "View: Toggle Breadcrumbs", [], |w, _win, cx| w.toggle_view_setting("breadcrumbs.enabled", json!(false), json!(true), cx);
    RevealActiveFile, "File: Reveal Active File in Explorer", [], |w, _win, cx| w.reveal_active_file(cx);
    SetRulers, "View: Column Rulers…", [], |w, _win, cx| w.set_rulers(cx);
    ZoomIn, "View: Zoom In", ["secondary-=", "secondary-shift-=", "secondary-+"], |w, _win, cx| w.zoom(Some(1), cx);
    ZoomOut, "View: Zoom Out", ["secondary--"], |w, _win, cx| w.zoom(Some(-1), cx);
    ZoomReset, "View: Reset Zoom", ["secondary-0"], |w, _win, cx| w.zoom(None, cx);
    FullScreen, "View: Full Screen", [], |w, win, _cx| w.toggle_full_screen(win);
    AlwaysOnTop, "View: Always on Top", [], |w, win, cx| w.toggle_on_top(win, cx);
    ToggleTail, "View: Follow (Tail) Mode", [], |w, _win, cx| w.toggle_tail(cx);
    ShowStatistics, "View: Document Statistics", ["secondary-k i"], |w, _win, cx| w.show_statistics(cx);
    // ---- languages (ui::stores)
    ChangeLanguage, "Language: Change Language Mode…", [], |w, _win, cx| w.change_language(cx);
    DefineLanguage, "Language: Define Your Language…", [], |w, _win, cx| w.open_store_file("languages", cx);
    ReloadLanguages, "Language: Reload User Languages", [], |w, _win, cx| w.reload_languages(cx);
    // ---- Tools menu (ui::macros_view, ui::user_tools, ui::stores)
    ToggleRecording, "Macro: Start/Stop Macro Recording", ["secondary-shift-r"], |w, _win, cx| w.toggle_recording(cx);
    PlayMacro, "Macro: Play Macro", ["secondary-shift-m"], |w, win, cx| w.play_last(Times::Count(1), false, win, cx);
    PlayMacroTimes, "Macro: Play Macro Multiple Times…", [], |w, _win, cx| w.play_several(cx);
    PlayMacroToEnd, "Macro: Play Macro to End of File", ["secondary-k secondary-shift-m"], |w, win, cx| w.play_last(Times::UntilEnd, false, win, cx);
    PlayMacroOnLines, "Macro: Play Macro on Each Selected Line", [], |w, win, cx| w.play_last(Times::Count(1), true, win, cx);
    SaveMacro, "Macro: Save Recorded Macro…", [], |w, _win, cx| w.save_macro(cx);
    RunSavedMacro, "Macro: Run Saved Macro…", [], |w, _win, cx| w.run_saved_macro(cx);
    ViewMacroSteps, "Macro: View Recorded Macro Steps", [], |w, _win, cx| w.show_macro_steps(cx);
    EditMacros, "Macro: Edit Saved Macros (JSON)", [], |w, _win, cx| w.open_store_file("macros", cx);
    RunUserTool, "Tools: Run User Tool…", ["secondary-k r"], |w, _win, cx| w.pick_tool(cx);
    RunUserTool1, "Tools: Run User Tool 1", ["secondary-1"], |w, _win, cx| w.run_tool_number(1, cx);
    RunUserTool2, "Tools: Run User Tool 2", ["secondary-2"], |w, _win, cx| w.run_tool_number(2, cx);
    RunUserTool3, "Tools: Run User Tool 3", ["secondary-3"], |w, _win, cx| w.run_tool_number(3, cx);
    RunUserTool4, "Tools: Run User Tool 4", ["secondary-4"], |w, _win, cx| w.run_tool_number(4, cx);
    ConfigureTools, "Tools: Configure User Tools", [], |w, _win, cx| w.open_store_file("tools", cx);
    FilterText, "Tools: Run Selection Through Command (Text Filter)…", [], |w, _win, cx| w.filter_through_command(cx);
    ExternalTerminal, "Terminal: Open in External Terminal", [], |w, _win, cx| w.external_terminal(cx);
    AddClip, "Clips: Add Selection to Clip Library…", [], |w, _win, cx| w.add_clip(cx);
    InsertClip, "Clips: Insert Clip…", [], |w, _win, cx| w.pick_clip(cx);
    EditClips, "Clips: Edit Clip Library (JSON)", [], |w, _win, cx| w.open_store_file("clips", cx);
    SpellingSuggestions, "Spelling: Suggestions…", [], |w, _win, cx| w.spelling_suggestions(cx);
    AddWord, "Spelling: Add Word at Cursor to Dictionary", [], |w, _win, cx| w.add_word_at_caret(cx);
    DocumentClasses, "Preferences: Document Classes…", [], |w, _win, cx| w.open_settings_file(cx);
    EditSnippets, "Preferences: Edit Snippets", [], |w, _win, cx| w.open_store_file("snippets", cx);
    BackUpSettings, "Preferences: Back Up Settings…", [], |w, _win, cx| w.back_up_settings(cx);
    RestoreSettings, "Preferences: Restore Settings…", [], |w, _win, cx| w.restore_settings(cx);
    ShortcutsJson, "Preferences: Open Keyboard Shortcuts (JSON)", [], |w, _win, cx| w.open_store_file("keybindings", cx);
    // ---- Java (ui::java_view)
    RebuildJavaIndex, "Java: Rebuild Java Index", [], |w, _win, cx| w.rebuild_java_index(cx);
    GoToJavaClass, "Java: Go to Java Class…", [], |w, _win, cx| w.go_to_java_class(cx);
    // ---- print and Help (ui::help)
    Print, "File: Print…", [], |w, _win, cx| w.print(cx);
    KeyboardReference, "Help: Keyboard Reference", [], |w, _win, cx| w.show_keyboard_reference(cx);
    About, "Help: About TextMason", [], |w, _win, cx| w.show_about(cx);
    Notices, "Help: Third-Party Notices", [], |w, _win, cx| w.show_third_party_notices(cx);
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

/// The bindings for this platform, with the user's changes (crate::keymap).
pub fn bindings(overrides: &Value, mac: bool, cx: &App) -> Vec<KeyBinding> {
    let context = KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
    let mut out = vec![];
    let mut bind = |key: &str, action: Box<dyn Action>| out.extend(KeyBinding::load(key, action, context.clone(), false, None, cx).ok());
    for ((_, keys), (_, _, make)) in crate::keymap::effective(overrides, mac).into_iter().zip(table()) {
        keys.iter().flat_map(|k| crate::keymap::spellings(k)).for_each(|k| bind(&k, make()));
    }
    for (key, id) in crate::keymap::macro_keys(overrides, mac) {
        bind(&key, Box::new(super::macros_view::RunSavedMacroById(id)));
    }
    out
}

/// The default bindings (`secondary-` resolves to Cmd or Ctrl through the app).
pub fn key_bindings(mac: bool, cx: &App) -> Vec<KeyBinding> {
    bindings(&Value::Null, mac, cx)
}

/// The commands shown in the palette: (title, first key for this platform, constructor).
pub fn palette(mac: bool) -> Vec<(&'static str, String, fn() -> Box<dyn Action>)> {
    palette_with(&Value::Null, mac)
}

/// [`palette`] with the user's shortcuts.
pub fn palette_with(overrides: &Value, mac: bool) -> Vec<(&'static str, String, fn() -> Box<dyn Action>)> {
    let keys = crate::keymap::effective(overrides, mac);
    table().into_iter().zip(keys).filter(|((t, _, _), _)| !t.is_empty()).map(|((t, _, make), (_, keys))| (t, keys.first().map(|k| pretty_key(k, mac)).unwrap_or_default(), make)).collect()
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
        assert!(p.iter().any(|(title, keys, _)| *title == "View: Command Palette…" && keys == "Ctrl+Shift+P"));
        let mut titles: Vec<_> = p.iter().map(|(t, _, _)| *t).collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), p.len(), "palette titles are unique");
    }
}
