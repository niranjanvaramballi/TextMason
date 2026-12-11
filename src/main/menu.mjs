// Application menu. Every item dispatches a CommandRegistry id to the renderer.
import { Menu, app } from 'electron';

let KEYMAP = {};
const toAccel = (k) => k && !k.includes(' ') ? k.replace(/Ctrl/g, 'CmdOrCtrl').replace(/`/g, '`') : undefined;
const cmd = (label, id) => ({ label, id, accelerator: toAccel(KEYMAP[id]), registerAccelerator: false, click: (_i, win) => win && win.webContents.send('command', id) });
const sep = { type: 'separator' };

export function buildMenu({ recent = [], keymap = {} } = {}) {
  KEYMAP = keymap;
  const isMac = process.platform === 'darwin';
  const template = [
    ...(isMac ? [{ label: 'TextMason', submenu: [{ role: 'about' }, sep, cmd('Settings…', 'workbench.openSettings', 'Cmd+,'), sep, { role: 'hide' }, { role: 'hideOthers' }, { role: 'unhide' }, sep, { role: 'quit' }] }] : []),
    { label: '&File', submenu: [
      cmd('New File', 'file.new'), cmd('New from Template…', 'file.newFromTemplate'), cmd('Open File…', 'file.open'), cmd('Open Folder…', 'file.openFolder'),
      { label: 'Open Recent', submenu: recent.length ? [...recent.slice(0, 15).map((p) => ({ label: p, click: (_i, w) => w && w.webContents.send('open-files', [p]) })), sep, cmd('Clear Recent', 'file.clearRecent')] : [{ label: '(none)', enabled: false }] },
      cmd('Reopen Closed File', 'file.reopenClosed'), sep,
      cmd('Save', 'file.save'), cmd('Save As…', 'file.saveAs'), cmd('Save All', 'file.saveAll'), cmd('Save with Encoding…', 'file.saveWithEncoding'), cmd('Reopen with Encoding…', 'file.reopenWithEncoding'), sep,
      cmd('Revert File', 'file.revert'), cmd('Toggle Read-Only', 'file.toggleReadOnly'), cmd('File Properties', 'file.properties'), sep,
      cmd('Print…', 'file.print'), sep,
      cmd('Close', 'file.close'), cmd('Close All', 'file.closeAll'), cmd('Close Others', 'file.closeOthers'),
      ...(isMac ? [] : [sep, cmd('Settings', 'workbench.openSettings'), sep, { role: 'quit', label: 'Exit' }]),
    ] },
    { label: '&Edit', submenu: [
      cmd('Undo', 'edit.undo'), cmd('Redo', 'edit.redo'), cmd('Undo to Last Save', 'edit.undoToSave'), sep,
      { role: 'cut' }, { role: 'copy' }, { role: 'paste' }, cmd('Paste from History…', 'edit.pasteFromHistory'), sep,
      cmd('Select All', 'edit.selectAll'), cmd('Select All Occurrences', 'editor.action.selectHighlights'), cmd('Add Next Occurrence', 'editor.action.addSelectionToNextFindMatch'), sep,
      { label: 'Line', submenu: [cmd('Duplicate Line/Selection', 'edit.duplicate'), cmd('Delete Line', 'editor.action.deleteLines'), cmd('Move Line Up', 'editor.action.moveLinesUpAction'), cmd('Move Line Down', 'editor.action.moveLinesDownAction'), cmd('Join Lines', 'text.joinLines'), cmd('Join Lines with Spaces', 'text.joinLinesSpaces'), cmd('Split Lines at Width…', 'text.splitLines'), cmd('Insert Line Above', 'editor.action.insertLineBefore'), cmd('Insert Line Below', 'editor.action.insertLineAfter'), cmd('Transpose Letters', 'editor.action.transposeLetters')] },
      { label: 'Transpose', submenu: [cmd('Characters', 'edit.transposeChars'), cmd('Words', 'edit.transposeWords'), cmd('Lines', 'edit.transposeLines')] },
      { label: 'Paragraph', submenu: [cmd('Reflow to Wrap Column', 'text.reflowParagraph'), cmd('Join Lines of Each Paragraph', 'text.joinParagraphs')] },
      { label: 'Case', submenu: [cmd('UPPERCASE', 'text.upper'), cmd('lowercase', 'text.lower'), cmd('Title Case', 'text.title'), cmd('Sentence case', 'text.sentence'), cmd('iNVERT cASE', 'text.invert')] },
      { label: 'Indent & Whitespace', submenu: [cmd('Indent', 'editor.action.indentLines'), cmd('Outdent', 'editor.action.outdentLines'), cmd('Tabs to Spaces', 'text.tabsToSpaces'), cmd('Leading Spaces to Tabs', 'text.spacesToTabs'), cmd('Trim Trailing Whitespace', 'text.trimTrailing'), cmd('Trim Leading Whitespace', 'text.trimLeading'), cmd('Trim Both', 'text.trimBoth')] },
      { label: 'Comment', submenu: [cmd('Toggle Line Comment', 'editor.action.commentLine'), cmd('Toggle Block Comment', 'editor.action.blockComment')] },
      { label: 'Insert', submenu: [cmd('Date/Time', 'edit.insertDateTime'), cmd('File Contents…', 'edit.insertFile'), cmd('Special Character…', 'edit.insertChar'), cmd('Column Editor…', 'edit.columnEditor')] },
      sep, cmd('Block Select Mode', 'edit.toggleBlockSelect'), cmd('Toggle Overtype', 'edit.toggleOvertype'),
    ] },
    { label: '&Search', submenu: [
      cmd('Find', 'actions.find'), cmd('Replace', 'editor.action.startFindReplaceAction'), cmd('Advanced Find / Replace…', 'search.advanced'), sep,
      cmd('Find in Files…', 'search.findInFiles'), cmd('Replace in Files…', 'search.replaceInFiles'), sep,
      cmd('Go to Line…', 'nav.gotoLine'), cmd('Go to Matching Bracket', 'editor.action.jumpToBracket'), cmd('Go to Definition', 'editor.action.revealDefinition'), cmd('Go to Symbol in File…', 'nav.gotoSymbol'), sep,
      cmd('Navigate Back', 'nav.back'), cmd('Navigate Forward', 'nav.forward'), cmd('Go to Last Edit Location', 'nav.lastEdit'), sep,
      { label: 'Bookmarks', submenu: [cmd('Toggle Bookmark', 'bookmark.toggle'), cmd('Next Bookmark', 'bookmark.next'), cmd('Previous Bookmark', 'bookmark.prev'), cmd('Clear Bookmarks', 'bookmark.clear'), sep, cmd('Bookmark Lines Matching…', 'bookmark.markMatching'), cmd('Inverse Bookmarks', 'bookmark.inverse'), sep, cmd('Copy Bookmarked Lines', 'bookmark.copyLines'), cmd('Cut Bookmarked Lines', 'bookmark.cutLines'), cmd('Delete Bookmarked Lines', 'bookmark.deleteLines'), cmd('Delete Unmarked Lines', 'bookmark.deleteUnmarked')] },
    ] },
    { label: '&View', submenu: [
      cmd('Command Palette…', 'workbench.commandPalette'), cmd('Quick Open…', 'workbench.quickOpen'), cmd('Switch Document…', 'workbench.switchDocument'), sep,
      cmd('Toggle Side Bar', 'view.toggleSidebar'), cmd('Toggle Panel', 'view.togglePanel'), cmd('Toggle Status Bar', 'view.toggleStatusBar'), sep,
      cmd('Explorer', 'view.explorer'), cmd('Search', 'view.search'), cmd('Outline / Function List', 'view.outline'), cmd('Clip Library', 'view.clips'), cmd('Macros & Tools', 'view.macros'), sep,
      cmd('Split Editor', 'view.split'), cmd('Toggle Split Orientation', 'view.splitOrientation'), cmd('Clone Document to Other Group', 'view.clone'), cmd('Move Document to Other Group', 'view.moveToOther'), cmd('Synchronized Scrolling', 'view.syncScroll'), sep,
      cmd('Word Wrap', 'view.wordWrap'), cmd('Spell Check', 'spell.toggle'), cmd('Show Whitespace', 'view.whitespace'), cmd('Show End of Line', 'view.eol'), cmd('Indent Guides', 'view.indentGuides'), cmd('Line Numbers', 'view.lineNumbers'), cmd('Minimap / Document Map', 'view.minimap'), cmd('Column Rulers…', 'view.rulers'), sep,
      cmd('Zoom In', 'view.zoomIn'), cmd('Zoom Out', 'view.zoomOut'), cmd('Reset Zoom', 'view.zoomReset'), sep,
      cmd('Full Screen', 'view.fullscreen'), cmd('Always on Top', 'view.alwaysOnTop'), cmd('Fold All', 'editor.foldAll'), cmd('Unfold All', 'editor.unfoldAll'), sep,
      cmd('Hex View', 'view.hex'), cmd('Markdown / HTML Preview', 'view.preview'), cmd('Follow (Tail) Mode', 'view.tail'), cmd('Document Statistics', 'view.stats'),
    ] },
    { label: '&Language', submenu: [cmd('Change Language Mode…', 'lang.change'), cmd('Define Your Language…', 'lang.define'), cmd('Reload User Languages', 'lang.reload'), sep, cmd('Format Document', 'editor.action.formatDocument'), cmd('Change End of Line…', 'file.changeEol'), cmd('Change Indentation…', 'file.changeIndent')] },
    { label: '&Text', submenu: [
      cmd('Sort Lines…', 'text.sortDialog'), cmd('Sort Ascending', 'text.sortAsc'), cmd('Sort Descending', 'text.sortDesc'), cmd('Remove Duplicate Lines', 'text.dedupe'), cmd('Remove Consecutive Duplicates', 'text.dedupeConsecutive'), cmd('Delete Blank Lines', 'text.deleteBlank'), cmd('Reverse Lines', 'text.reverse'), cmd('Shuffle Lines', 'text.shuffle'), sep,
      cmd('Align on…', 'text.align'), sep,
      { label: 'Encode / Decode', submenu: [cmd('Base64 Encode', 'text.b64enc'), cmd('Base64 Decode', 'text.b64dec'), cmd('URL Encode (full)', 'text.urlenc'), cmd('URL Encode (selective)', 'text.urlencSel'), cmd('URL Decode', 'text.urldec'), cmd('HTML Entity Encode', 'text.htmlenc'), cmd('HTML Entity Decode', 'text.htmldec'), cmd('JSON Escape', 'text.jsonEsc'), cmd('JSON Unescape', 'text.jsonUnesc')] },
      { label: 'Format', submenu: [cmd('JSON Pretty Print', 'text.jsonPretty'), cmd('JSON Minify', 'text.jsonMinify'), cmd('XML Pretty Print', 'text.xmlPretty'), cmd('Format SQL', 'text.sqlFormat'), sep, cmd('Validate JSON', 'text.jsonValidate'), cmd('Validate XML', 'text.xmlValidate')] },
      { label: 'Convert', submenu: [cmd('JSON to XML', 'text.jsonToXml'), cmd('XML to JSON', 'text.xmlToJson'), cmd('Unix Timestamp ↔ Date', 'text.timestamp'), cmd('Insert UUID', 'text.uuid')] },
      { label: 'Hash to Clipboard', submenu: [cmd('MD5', 'text.md5'), cmd('SHA-1', 'text.sha1'), cmd('SHA-256', 'text.sha256')] },
    ] },
    { label: '&Compare', submenu: [
      cmd('Compare Two Documents…', 'compare.two'), cmd('Compare with Saved', 'compare.withSaved'), cmd('Compare Clipboard with Document', 'compare.withClipboard'), cmd('Compare Selections', 'compare.selections'), sep,
      cmd('Compare Folders…', 'compare.folders'), cmd('Compare Binary Files…', 'compare.binary'), sep,
      cmd('Next Difference', 'compare.next'), cmd('Previous Difference', 'compare.prev'), cmd('Export Comparison Report…', 'compare.export'), sep,
      cmd('Merge Two Files…', 'merge.twoWay'), cmd('Merge Three Files (with Base)…', 'merge.threeWay'), cmd('Resolve Conflict Markers in Merge View', 'merge.resolveMarkers'), cmd('Remove Conflict Markers…', 'merge.stripMarkers'), sep,
      { label: 'Git', submenu: [cmd('Show Source Control', 'view.git'), cmd('Refresh Status', 'git.refresh'), sep, cmd('Compare with HEAD', 'git.compareWithHead'), cmd('Compare Staged with HEAD', 'git.compareStaged'), cmd('File History…', 'git.fileHistory'), cmd('Compare Commits…', 'git.compareCommits'), cmd('Compare Branches…', 'git.compareBranches'), sep, cmd('Stage Current File', 'git.stageFile'), cmd('Unstage Current File', 'git.unstageFile'), cmd('Resolve Conflict in Merge View', 'git.resolveConflict'),
        // ---- git: operations
        sep, cmd('Commit', 'git.commit'), cmd('Commit All', 'git.commitAll'), cmd('Commit (Amend)', 'git.commitAmend'), cmd('Discard Changes in Current File…', 'git.discardFile'), cmd('Toggle Blame Annotations', 'git.toggleBlame'), cmd('Show History (Graph)', 'git.showGraph'),
        sep, cmd('Fetch', 'git.fetch'), cmd('Pull', 'git.pull'), cmd('Push', 'git.push'), cmd('Sync (Pull then Push)', 'git.sync'), cmd('Publish Branch', 'git.publish'), cmd('Push (Force with Lease)…', 'git.forcePush'),
        { label: 'Branch', submenu: [cmd('Switch Branch / Checkout…', 'git.checkout'), cmd('Create Branch…', 'git.createBranch'), cmd('Create Branch From…', 'git.createBranchFrom'), cmd('Rename Branch…', 'git.renameBranch'), cmd('Delete Branch…', 'git.deleteBranch'), sep, cmd('Merge Branch into Current…', 'git.merge'), cmd('Rebase Current Branch onto…', 'git.rebase'), cmd('Interactive Rebase…', 'git.rebaseInteractive'), cmd('Cherry-Pick…', 'git.cherryPick'), cmd('Revert Commit…', 'git.revert'), cmd('Reset Current Branch…', 'git.reset'), sep, cmd('Continue', 'git.continue'), cmd('Skip', 'git.skip'), cmd('Abort', 'git.abort')] },
        { label: 'Stash', submenu: [cmd('Stash…', 'git.stash'), cmd('Apply Stash…', 'git.stashApply'), cmd('Pop Stash…', 'git.stashPop'), cmd('Show Stash…', 'git.stashShow'), cmd('Drop Stash…', 'git.stashDrop')] },
        { label: 'Tags & Remotes', submenu: [cmd('Create Tag…', 'git.createTag'), cmd('Delete Tag…', 'git.deleteTag'), cmd('Push Tag…', 'git.pushTag'), sep, cmd('Add Remote…', 'git.addRemote'), cmd('Rename Remote…', 'git.renameRemote'), cmd('Remove Remote…', 'git.removeRemote')] },
        sep, cmd('Delete Untracked Files…', 'git.clean'), cmd('Clone…', 'git.clone'), cmd('Initialize Repository…', 'git.init'), cmd('Run Git Command…', 'git.runCommand')] },
    ] },
    { label: '&Run', submenu: [ // ---- debug
      cmd('Start Debugging', 'debug.start'), cmd('Select and Start Debugging…', 'debug.selectAndStart'), cmd('Stop Debugging', 'debug.stop'), cmd('Restart Debugging', 'debug.restart'), sep,
      cmd('Continue / Pause', 'debug.continue'), cmd('Step Over', 'debug.stepOver'), cmd('Step Into', 'debug.stepInto'), cmd('Step Out', 'debug.stepOut'), sep,
      cmd('Toggle Breakpoint', 'debug.toggleBreakpoint'), cmd('Edit Breakpoint…', 'debug.editBreakpoint'), cmd('Add Function Breakpoint…', 'debug.addFunctionBreakpoint'), cmd('Remove All Breakpoints', 'debug.removeAllBreakpoints'), sep,
      cmd('Run and Debug View', 'view.debug'), cmd('Debug Console', 'debug.console'), cmd('Open launch.json', 'debug.openLaunch'), cmd('Create Launch Configuration…', 'debug.addConfiguration'),
    ] },
    { label: '&Tools', submenu: [
      cmd('Start/Stop Macro Recording', 'macro.toggleRecording'), cmd('Play Macro', 'macro.play'), cmd('Play Macro Multiple Times…', 'macro.playMultiple'), cmd('Play Macro to End of File', 'macro.playToEnd'), cmd('Play Macro on Each Selected Line', 'macro.playOnSelection'), cmd('Save Recorded Macro…', 'macro.save'), cmd('Run Saved Macro…', 'macro.runSaved'), sep,
      cmd('Run User Tool…', 'tools.run'), cmd('Configure User Tools', 'tools.configure'), cmd('Run Selection Through Command (Text Filter)…', 'tools.filterAdhoc'), sep,
      cmd('New Terminal', 'terminal.new'), cmd('Open in External Terminal', 'terminal.external'), sep,
      cmd('Keyboard Shortcuts', 'workbench.keybindings'), cmd('Document Classes…', 'workbench.documentClasses'), cmd('Edit Snippets', 'workbench.snippets'), cmd('Back Up Settings…', 'workbench.backup'), cmd('Restore Settings…', 'workbench.restore'), cmd('Rebuild Java Index', 'java.reindex'),
    ] },
    { label: '&Window', submenu: [cmd('Next Document', 'workbench.nextTab'), cmd('Previous Document', 'workbench.prevTab'), cmd('Focus Other Group', 'view.focusOther'), sep, { role: 'minimize' }, ...(isMac ? [{ role: 'zoom' }] : []), ...(app.isPackaged ? [] : [{ role: 'toggleDevTools', label: 'Developer Tools' }])] },
    { label: '&Help', submenu: [cmd('Keyboard Reference', 'help.keymap'), cmd('About TextMason', 'help.about'), cmd('Third-Party Notices', 'help.notices')] },
  ];
  return Menu.buildFromTemplate(template);
}
