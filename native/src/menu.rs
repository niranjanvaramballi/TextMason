//! The menu bar as data, and the ids commands have in key binding files, macros and menus. A command is found by its
//! palette title: "Category: Label", where the label is the menu's.
use crate::ui::actions;
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Debug)]
pub enum Item {
    /// (label, command id)
    Command(&'static str, &'static str),
    Menu(&'static str, &'static [Item]),
    Separator,
    /// The list of recent files and folders.
    Recent(&'static str),
}
use Item::{Command, Menu, Recent, Separator};

pub const MENUS: &[(&str, &[Item])] = &[
    ("File", &[
        Command("New File", "file.new"),
        Command("New from Template…", "file.newFromTemplate"),
        Command("Open File…", "file.open"),
        Command("Open Folder…", "file.openFolder"),
        Recent("Open Recent"),
        Command("Reopen Closed File", "file.reopenClosed"),
        Separator,
        Command("Save", "file.save"),
        Command("Save As…", "file.saveAs"),
        Command("Save All", "file.saveAll"),
        Command("Save with Encoding…", "file.saveWithEncoding"),
        Command("Reopen with Encoding…", "file.reopenWithEncoding"),
        Separator,
        Command("Revert File", "file.revert"),
        Command("Toggle Read-Only", "file.toggleReadOnly"),
        Command("File Properties", "file.properties"),
        Separator,
        Command("Print…", "file.print"),
        Separator,
        Command("Close", "file.close"),
        Command("Close All", "file.closeAll"),
        Command("Close Others", "file.closeOthers"),
        Separator,
        Command("Settings", "workbench.openSettings"),
        Separator,
        Command("Exit", "app.quit"),
    ]),
    ("Edit", &[
        Command("Undo", "edit.undo"),
        Command("Redo", "edit.redo"),
        Command("Undo to Last Save", "edit.undoToSave"),
        Separator,
        Command("Cut", "edit.cut"),
        Command("Copy", "edit.copy"),
        Command("Paste", "edit.paste"),
        Command("Paste from History…", "edit.pasteFromHistory"),
        Separator,
        Command("Select All", "edit.selectAll"),
        Command("Select All Occurrences", "editor.action.selectHighlights"),
        Command("Add Next Occurrence", "editor.action.addSelectionToNextFindMatch"),
        Separator,
        Menu("Line", &[
            Command("Duplicate Line/Selection", "edit.duplicate"),
            Command("Delete Line", "editor.action.deleteLines"),
            Command("Move Line Up", "editor.action.moveLinesUpAction"),
            Command("Move Line Down", "editor.action.moveLinesDownAction"),
            Command("Join Lines", "text.joinLines"),
            Command("Join Lines with Spaces", "text.joinLinesSpaces"),
            Command("Split Lines at Width…", "text.splitLines"),
            Command("Insert Line Above", "editor.action.insertLineBefore"),
            Command("Insert Line Below", "editor.action.insertLineAfter"),
            Command("Transpose Letters", "editor.action.transposeLetters"),
        ]),
        Menu("Transpose", &[
            Command("Characters", "edit.transposeChars"),
            Command("Words", "edit.transposeWords"),
            Command("Lines", "edit.transposeLines"),
        ]),
        Menu("Paragraph", &[
            Command("Reflow to Wrap Column", "text.reflowParagraph"),
            Command("Join Lines of Each Paragraph", "text.joinParagraphs"),
        ]),
        Menu("Case", &[
            Command("UPPERCASE", "text.upper"),
            Command("lowercase", "text.lower"),
            Command("Title Case", "text.title"),
            Command("Sentence case", "text.sentence"),
            Command("iNVERT cASE", "text.invert"),
        ]),
        Menu("Indent & Whitespace", &[
            Command("Indent", "editor.action.indentLines"),
            Command("Outdent", "editor.action.outdentLines"),
            Command("Tabs to Spaces", "text.tabsToSpaces"),
            Command("Leading Spaces to Tabs", "text.spacesToTabs"),
            Command("Trim Trailing Whitespace", "text.trimTrailing"),
            Command("Trim Leading Whitespace", "text.trimLeading"),
            Command("Trim Both", "text.trimBoth"),
        ]),
        Menu("Comment", &[
            Command("Toggle Line Comment", "editor.action.commentLine"),
            Command("Toggle Block Comment", "editor.action.blockComment"),
        ]),
        Menu("Insert", &[
            Command("Date/Time", "edit.insertDateTime"),
            Command("File Contents…", "edit.insertFile"),
            Command("Special Character…", "edit.insertChar"),
            Command("Column Editor…", "edit.columnEditor"),
        ]),
        Separator,
        Command("Block Select Mode", "edit.toggleBlockSelect"),
        Command("Toggle Overtype", "edit.toggleOvertype"),
    ]),
    ("Search", &[
        Command("Find", "actions.find"),
        Command("Replace", "editor.action.startFindReplaceAction"),
        Command("Advanced Find / Replace…", "search.advanced"),
        Separator,
        Command("Find in Files…", "search.findInFiles"),
        Command("Replace in Files…", "search.replaceInFiles"),
        Separator,
        Command("Go to Line…", "nav.gotoLine"),
        Command("Go to Matching Bracket", "editor.action.jumpToBracket"),
        Command("Go to Definition", "editor.action.revealDefinition"),
        Command("Go to Symbol in File…", "nav.gotoSymbol"),
        Separator,
        Command("Navigate Back", "nav.back"),
        Command("Navigate Forward", "nav.forward"),
        Command("Go to Last Edit Location", "nav.lastEdit"),
        Separator,
        Menu("Bookmarks", &[
            Command("Toggle Bookmark", "bookmark.toggle"),
            Command("Next Bookmark", "bookmark.next"),
            Command("Previous Bookmark", "bookmark.prev"),
            Command("Clear Bookmarks", "bookmark.clear"),
            Separator,
            Command("Bookmark Lines Matching…", "bookmark.markMatching"),
            Command("Inverse Bookmarks", "bookmark.inverse"),
            Separator,
            Command("Copy Bookmarked Lines", "bookmark.copyLines"),
            Command("Cut Bookmarked Lines", "bookmark.cutLines"),
            Command("Delete Bookmarked Lines", "bookmark.deleteLines"),
            Command("Delete Unmarked Lines", "bookmark.deleteUnmarked"),
        ]),
    ]),
    ("View", &[
        Command("Command Palette…", "workbench.commandPalette"),
        Command("Quick Open…", "workbench.quickOpen"),
        Command("Switch Document…", "workbench.switchDocument"),
        Separator,
        Command("Toggle Side Bar", "view.toggleSidebar"),
        Command("Toggle Panel", "view.togglePanel"),
        Command("Toggle Status Bar", "view.toggleStatusBar"),
        Separator,
        Command("Explorer", "view.explorer"),
        Command("Search", "view.search"),
        Command("Outline / Function List", "view.outline"),
        Command("Clip Library", "view.clips"),
        Command("Macros & Tools", "view.macros"),
        Separator,
        Command("Split Editor", "view.split"),
        Command("Toggle Split Orientation", "view.splitOrientation"),
        Command("Clone Document to Other Group", "view.clone"),
        Command("Move Document to Other Group", "view.moveToOther"),
        Command("Synchronized Scrolling", "view.syncScroll"),
        Separator,
        Command("Word Wrap", "view.wordWrap"),
        Command("Spell Check", "spell.toggle"),
        Command("Show Whitespace", "view.whitespace"),
        Command("Show End of Line", "view.eol"),
        Command("Indent Guides", "view.indentGuides"),
        Command("Line Numbers", "view.lineNumbers"),
        Command("Minimap / Document Map", "view.minimap"),
        Command("Column Rulers…", "view.rulers"),
        Separator,
        Command("Zoom In", "view.zoomIn"),
        Command("Zoom Out", "view.zoomOut"),
        Command("Reset Zoom", "view.zoomReset"),
        Separator,
        Command("Full Screen", "view.fullscreen"),
        Command("Always on Top", "view.alwaysOnTop"),
        Command("Fold All", "editor.foldAll"),
        Command("Unfold All", "editor.unfoldAll"),
        Separator,
        Command("Hex View", "view.hex"),
        Command("Markdown / HTML Preview", "view.preview"),
        Command("Follow (Tail) Mode", "view.tail"),
        Command("Document Statistics", "view.stats"),
    ]),
    ("Language", &[
        Command("Change Language Mode…", "lang.change"),
        Command("Define Your Language…", "lang.define"),
        Command("Reload User Languages", "lang.reload"),
        Separator,
        Command("Format Document", "editor.action.formatDocument"),
        Command("Change End of Line…", "file.changeEol"),
        Command("Change Indentation…", "file.changeIndent"),
    ]),
    ("Text", &[
        Command("Sort Lines…", "text.sortDialog"),
        Command("Sort Ascending", "text.sortAsc"),
        Command("Sort Descending", "text.sortDesc"),
        Command("Remove Duplicate Lines", "text.dedupe"),
        Command("Remove Consecutive Duplicates", "text.dedupeConsecutive"),
        Command("Delete Blank Lines", "text.deleteBlank"),
        Command("Reverse Lines", "text.reverse"),
        Command("Shuffle Lines", "text.shuffle"),
        Separator,
        Command("Align on…", "text.align"),
        Separator,
        Menu("Encode / Decode", &[
            Command("Base64 Encode", "text.b64enc"),
            Command("Base64 Decode", "text.b64dec"),
            Command("URL Encode (full)", "text.urlenc"),
            Command("URL Encode (selective)", "text.urlencSel"),
            Command("URL Decode", "text.urldec"),
            Command("HTML Entity Encode", "text.htmlenc"),
            Command("HTML Entity Decode", "text.htmldec"),
            Command("JSON Escape", "text.jsonEsc"),
            Command("JSON Unescape", "text.jsonUnesc"),
        ]),
        Menu("Format", &[
            Command("JSON Pretty Print", "text.jsonPretty"),
            Command("JSON Minify", "text.jsonMinify"),
            Command("XML Pretty Print", "text.xmlPretty"),
            Command("Format SQL", "text.sqlFormat"),
            Separator,
            Command("Validate JSON", "text.jsonValidate"),
            Command("Validate XML", "text.xmlValidate"),
        ]),
        Menu("Convert", &[
            Command("JSON to XML", "text.jsonToXml"),
            Command("XML to JSON", "text.xmlToJson"),
            Command("Unix Timestamp ↔ Date", "text.timestamp"),
            Command("Insert UUID", "text.uuid"),
        ]),
        Menu("Hash to Clipboard", &[
            Command("MD5", "text.md5"),
            Command("SHA-1", "text.sha1"),
            Command("SHA-256", "text.sha256"),
        ]),
    ]),
    ("Compare", &[
        Command("Compare Two Documents…", "compare.two"),
        Command("Compare with Saved", "compare.withSaved"),
        Command("Compare Clipboard with Document", "compare.withClipboard"),
        Command("Compare Selections", "compare.selections"),
        Separator,
        Command("Compare Folders…", "compare.folders"),
        Command("Compare Binary Files…", "compare.binary"),
        Separator,
        Command("Next Difference", "compare.next"),
        Command("Previous Difference", "compare.prev"),
        Command("Export Comparison Report…", "compare.export"),
        Separator,
        Command("Merge Two Files…", "merge.twoWay"),
        Command("Merge Three Files (with Base)…", "merge.threeWay"),
        Command("Resolve Conflict Markers in Merge View", "merge.resolveMarkers"),
        Command("Remove Conflict Markers…", "merge.stripMarkers"),
        Separator,
        Menu("Git", &[
            Command("Show Source Control", "view.git"),
            Command("Refresh Status", "git.refresh"),
            Separator,
            Command("Compare with HEAD", "git.compareWithHead"),
            Command("Compare Staged with HEAD", "git.compareStaged"),
            Command("File History…", "git.fileHistory"),
            Command("Compare Commits…", "git.compareCommits"),
            Command("Compare Branches…", "git.compareBranches"),
            Separator,
            Command("Stage Current File", "git.stageFile"),
            Command("Unstage Current File", "git.unstageFile"),
            Command("Resolve Conflict in Merge View", "git.resolveConflict"),
            Separator,
            Command("Commit", "git.commit"),
            Command("Commit All", "git.commitAll"),
            Command("Commit (Amend)", "git.commitAmend"),
            Command("Discard Changes in Current File…", "git.discardFile"),
            Command("Toggle Blame Annotations", "git.toggleBlame"),
            Command("Show History (Graph)", "git.showGraph"),
            Separator,
            Command("Fetch", "git.fetch"),
            Command("Pull", "git.pull"),
            Command("Push", "git.push"),
            Command("Sync (Pull then Push)", "git.sync"),
            Command("Publish Branch", "git.publish"),
            Command("Push (Force with Lease)…", "git.forcePush"),
            Menu("Branch", &[
                Command("Switch Branch / Checkout…", "git.checkout"),
                Command("Create Branch…", "git.createBranch"),
                Command("Create Branch From…", "git.createBranchFrom"),
                Command("Rename Branch…", "git.renameBranch"),
                Command("Delete Branch…", "git.deleteBranch"),
                Separator,
                Command("Merge Branch into Current…", "git.merge"),
                Command("Rebase Current Branch onto…", "git.rebase"),
                Command("Interactive Rebase…", "git.rebaseInteractive"),
                Command("Cherry-Pick…", "git.cherryPick"),
                Command("Revert Commit…", "git.revert"),
                Command("Reset Current Branch…", "git.reset"),
                Separator,
                Command("Continue", "git.continue"),
                Command("Skip", "git.skip"),
                Command("Abort", "git.abort"),
            ]),
            Menu("Stash", &[
                Command("Stash…", "git.stash"),
                Command("Apply Stash…", "git.stashApply"),
                Command("Pop Stash…", "git.stashPop"),
                Command("Show Stash…", "git.stashShow"),
                Command("Drop Stash…", "git.stashDrop"),
            ]),
            Menu("Tags & Remotes", &[
                Command("Create Tag…", "git.createTag"),
                Command("Delete Tag…", "git.deleteTag"),
                Command("Push Tag…", "git.pushTag"),
                Separator,
                Command("Add Remote…", "git.addRemote"),
                Command("Rename Remote…", "git.renameRemote"),
                Command("Remove Remote…", "git.removeRemote"),
            ]),
            Separator,
            Command("Delete Untracked Files…", "git.clean"),
            Command("Clone…", "git.clone"),
            Command("Initialize Repository…", "git.init"),
            Command("Run Git Command…", "git.runCommand"),
        ]),
    ]),
    ("Run", &[
        Command("Start Debugging", "debug.start"),
        Command("Select and Start Debugging…", "debug.selectAndStart"),
        Command("Stop Debugging", "debug.stop"),
        Command("Restart Debugging", "debug.restart"),
        Separator,
        Command("Continue / Pause", "debug.continue"),
        Command("Step Over", "debug.stepOver"),
        Command("Step Into", "debug.stepInto"),
        Command("Step Out", "debug.stepOut"),
        Separator,
        Command("Toggle Breakpoint", "debug.toggleBreakpoint"),
        Command("Edit Breakpoint…", "debug.editBreakpoint"),
        Command("Add Function Breakpoint…", "debug.addFunctionBreakpoint"),
        Command("Remove All Breakpoints", "debug.removeAllBreakpoints"),
        Separator,
        Command("Run and Debug View", "view.debug"),
        Command("Debug Console", "debug.console"),
        Command("Open launch.json", "debug.openLaunch"),
        Command("Create Launch Configuration…", "debug.addConfiguration"),
    ]),
    ("Tools", &[
        Command("Start/Stop Macro Recording", "macro.toggleRecording"),
        Command("Play Macro", "macro.play"),
        Command("Play Macro Multiple Times…", "macro.playMultiple"),
        Command("Play Macro to End of File", "macro.playToEnd"),
        Command("Play Macro on Each Selected Line", "macro.playOnSelection"),
        Command("Save Recorded Macro…", "macro.save"),
        Command("Run Saved Macro…", "macro.runSaved"),
        Separator,
        Command("Run User Tool…", "tools.run"),
        Command("Configure User Tools", "tools.configure"),
        Command("Run Selection Through Command (Text Filter)…", "tools.filterAdhoc"),
        Separator,
        Command("New Terminal", "terminal.new"),
        Command("Open in External Terminal", "terminal.external"),
        Separator,
        Command("Keyboard Shortcuts", "workbench.keybindings"),
        Command("Document Classes…", "workbench.documentClasses"),
        Command("Edit Snippets", "workbench.snippets"),
        Command("Back Up Settings…", "workbench.backup"),
        Command("Restore Settings…", "workbench.restore"),
        Command("Rebuild Java Index", "java.reindex"),
    ]),
    ("Window", &[
        Command("Next Document", "workbench.nextTab"),
        Command("Previous Document", "workbench.prevTab"),
        Command("Focus Other Group", "view.focusOther"),
        Separator,
        Command("Minimize", "window.minimize"),
    ]),
    ("Help", &[
        Command("Keyboard Reference", "help.keymap"),
        Command("About TextMason", "help.about"),
        Command("Third-Party Notices", "help.notices"),
    ]),
];

/// Commands that are in no menu: (id, palette title).
const MORE: &[(&str, &str)] = &[
    ("editor.fold", "Fold: Fold"),
    ("editor.unfold", "Fold: Unfold"),
    ("editor.action.insertCursorAbove", "Selection: Add Cursor Above"),
    ("editor.action.insertCursorBelow", "Selection: Add Cursor Below"),
    ("editor.action.expandLineSelection", "Selection: Select Line"),
    ("editor.action.copyLinesUpAction", "Selection: Copy Line Up"),
    ("editor.action.copyLinesDownAction", "Selection: Copy Line Down"),
    ("editor.action.nextMatchFindAction", "Find: Find Next"),
    ("editor.action.previousMatchFindAction", "Find: Find Previous"),
    ("editor.action.triggerSuggest", "Edit: Trigger Completion"),
    ("editor.action.showHover", "Go: Show Hover"),
    ("workbench.switchDocumentBack", "View: Switch Document (backwards)…"),
    ("workbench.openSettingsJson", "Preferences: Open Settings (JSON)"),
    ("workbench.keybindingsJson", "Preferences: Open Keyboard Shortcuts (JSON)"),
    ("file.openRecent", "File: Open Recent…"),
    ("file.clearRecent", "File: Clear Recent Files"),
    ("file.closeFolder", "File: Close Folder"),
    ("view.unsplit", "View: Join Editor Groups"),
    ("terminal.toggle", "View: Toggle Terminal"),
    ("terminal.kill", "Terminal: Kill the Active Terminal"),
    ("lsp.rename", "Language Servers: Rename Symbol"),
    ("lsp.workspaceSymbol", "Language Servers: Go to Symbol in Workspace…"),
    ("git.pullRebase", "Git: Pull (Rebase)"),
    ("git.fetchAll", "Git: Fetch All (Prune)"),
    ("debug.pause", "Debug: Pause"),
    ("debug.addWatch", "Debug: Add Watch Expression…"),
    ("terminal.newWithShell", "Terminal: New Terminal with Shell…"),
    ("lsp.references", "Language Servers: Find All References"),
    ("spell.addWord", "Spelling: Add Word at Cursor to Dictionary"),
    ("search.findInOpen", "Search: Find in All Open Documents"),
    ("clips.addSelection", "Clips: Add Selection to Clip Library…"),
    ("clips.insert", "Clips: Insert Clip…"),
    ("clips.editJson", "Clips: Edit Clip Library (JSON)"),
    ("macro.viewSteps", "Macro: View Recorded Macro Steps"),
    ("macro.edit", "Macro: Edit Saved Macros (JSON)"),
    ("tools.run1", "Tools: Run User Tool 1"),
    ("tools.run2", "Tools: Run User Tool 2"),
    ("tools.run3", "Tools: Run User Tool 3"),
    ("tools.run4", "Tools: Run User Tool 4"),
];

/// Every command of the menus with the names of the menus above it.
pub fn commands() -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    fn walk(items: &'static [Item], path: &[&'static str], out: &mut Vec<(&'static str, &'static str, Vec<&'static str>)>) {
        for i in items {
            match i {
                Command(label, id) => out.push((label, id, path.to_vec())),
                Menu(label, items) => walk(items, &[path, &[label]].concat(), out),
                _ => {}
            }
        }
    }
    let mut out = vec![];
    MENUS.iter().for_each(|(label, items)| walk(items, &[label], &mut out));
    out
}

struct Ids {
    title: HashMap<&'static str, &'static str>,
    id: HashMap<&'static str, &'static str>,
}

fn ids() -> &'static Ids {
    static IDS: OnceLock<Ids> = OnceLock::new();
    IDS.get_or_init(|| {
        let titles: Vec<&'static str> = actions::table().into_iter().map(|c| c.0).filter(|t| !t.is_empty()).collect();
        let mut title: HashMap<&'static str, &'static str> = MORE.iter().filter(|(_, t)| titles.contains(t)).copied().collect();
        for (label, id, path) in commands() {
            let same: Vec<&'static str> = titles.iter().filter(|t| t.split_once(": ").is_some_and(|(_, l)| l == label)).copied().collect();
            // two menus can use the same word ("Refresh"): the category decides
            let by_menu = same.iter().find(|t| path.iter().any(|m| t.split_once(": ").is_some_and(|(c, _)| c == *m)));
            if let Some(t) = by_menu.or(same.first()) {
                title.insert(id, t);
            }
        }
        let id = title.iter().map(|(i, t)| (*t, *i)).collect();
        Ids { title, id }
    })
}

/// Commands the menus do not know get an id made from their title.
const OWN: &str = "native:";

pub fn title_of(id: &str) -> Option<&'static str> {
    match id.strip_prefix(OWN) {
        Some(t) => actions::table().into_iter().map(|c| c.0).find(|x| *x == t),
        None => ids().title.get(id).copied(),
    }
}

/// `None` for the keys that have no title.
pub fn id_of(title: &str) -> Option<String> {
    (!title.is_empty()).then(|| ids().id.get(title).map_or_else(|| format!("{OWN}{title}"), |i| i.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_command_exists() {
        let missing: Vec<String> = commands().into_iter().filter(|(_, id, _)| title_of(id).is_none()).map(|(l, id, _)| format!("{l} ({id})")).collect();
        let unexpected: Vec<_> = missing.iter().filter(|m| !NOT_THERE.contains(&m.as_str())).collect();
        assert!(unexpected.is_empty(), "commands without a palette entry: {unexpected:?}");
    }

    /// Belong to features that are not part of the native app yet.
    const NOT_THERE: &[&str] = &["Rebuild Java Index (java.reindex)"];

    #[test]
    fn ids_and_titles_go_both_ways() {
        for id in ["file.save", "text.upper", "git.pull", "edit.transposeWords", "editor.fold", "workbench.commandPalette", "text.md5"] {
            let t = title_of(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(id_of(t).as_deref(), Some(id));
        }
        assert!(MORE.iter().all(|(id, t)| title_of(id) == Some(t)), "{:?}", MORE.iter().filter(|(id, _)| title_of(id).is_none()).collect::<Vec<_>>());
        let own = id_of("Explorer: Refresh").unwrap();
        assert_eq!((own.as_str(), title_of(&own)), ("native:Explorer: Refresh", Some("Explorer: Refresh")));
        assert_eq!((id_of(""), title_of("nope"), title_of("native:nope")), (None, None, None));
    }

    #[test]
    fn the_menus_match_the_shared_description() {
        // the web UI's menu file, as long as it is there
        let Ok(text) = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../src-tauri/data/menu.json")) else { return };
        for (label, id, _) in commands().into_iter().filter(|c| !["app.quit", "edit.cut", "edit.copy", "edit.paste", "window.minimize"].contains(&c.1)) {
            assert!(text.contains(&format!("\"{id}\"")) && text.contains(&label), "{label} ({id})");
        }
    }
}
