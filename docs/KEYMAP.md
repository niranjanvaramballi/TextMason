# TextMason — Default Keymap

All shortcuts can be changed in **Tools → Keyboard Shortcuts** (or `keybindings.json`). On macOS, Ctrl means ⌘.
Ctrl+Alt+<letter> combinations are avoided because they type characters (AltGr) on many European keyboards. Shift+Alt+Up/Down is offered alongside Ctrl+Alt+Up/Down for adding cursors, because some graphics drivers use Ctrl+Alt+arrows to rotate the screen.

| Shortcut | Action | Command id |
|---|---|---|
| `Ctrl+Alt+Up` | Add Cursor Above | `editor.action.insertCursorAbove` |
| `Shift+Alt+Up` | Add Cursor Above | `editor.action.insertCursorAbove` |
| `Ctrl+Alt+Down` | Add Cursor Below | `editor.action.insertCursorBelow` |
| `Shift+Alt+Down` | Add Cursor Below | `editor.action.insertCursorBelow` |
| `Ctrl+D` | Add Next Occurrence | `editor.action.addSelectionToNextFindMatch` |
| `Ctrl+K F` | Advanced Find / Replace… | `search.advanced` |
| `Alt+Shift+B` | Block Select Mode | `edit.toggleBlockSelect` |
| `Ctrl+T` | Characters | `edit.transposeChars` |
| `Ctrl+Shift+F2` | Clear Bookmarks | `bookmark.clear` |
| `Ctrl+K L` | Clip Library | `view.clips` |
| `Ctrl+K V` | Clone Document to Other Group | `view.clone` |
| `Ctrl+W` | Close | `file.close` |
| `Ctrl+K Ctrl+W` | Close All | `file.closeAll` |
| `Alt+C` | Column Editor… | `edit.columnEditor` |
| `Ctrl+Shift+P` | Command Palette… | `workbench.commandPalette` |
| `F1` | Command Palette… | `workbench.commandPalette` |
| `Ctrl+K C` | Compare Two Documents… | `compare.two` |
| `Ctrl+K D` | Compare with Saved | `compare.withSaved` |
| `F5` | Continue / Pause | `debug.continue` |
| `Ctrl+K T` | Date/Time | `edit.insertDateTime` |
| `Ctrl+Shift+K` | Delete Line | `editor.action.deleteLines` |
| `Ctrl+K I` | Document Statistics | `view.stats` |
| `Ctrl+Shift+D` | Duplicate Line/Selection | `edit.duplicate` |
| `Ctrl+Shift+E` | Explorer | `view.explorer` |
| `Ctrl+F` | Find | `actions.find` |
| `Ctrl+Shift+F` | Find in Files… | `search.findInFiles` |
| `F3` | Find Next | `editor.action.nextMatchFindAction` |
| `Shift+F3` | Find Previous | `editor.action.previousMatchFindAction` |
| `Ctrl+K Ctrl+Right` | Focus Other Group | `view.focusOther` |
| `Ctrl+Shift+[` | Fold | `editor.fold` |
| `Ctrl+K Ctrl+0` | Fold All | `editor.foldAll` |
| `Shift+Alt+F` | Format Document | `editor.action.formatDocument` |
| `F12` | Go to Definition | `editor.action.revealDefinition` |
| `Ctrl+K Ctrl+Q` | Go to Last Edit Location | `nav.lastEdit` |
| `Ctrl+G` | Go to Line… | `nav.gotoLine` |
| `Ctrl+Shift+\` | Go to Matching Bracket | `editor.action.jumpToBracket` |
| `Ctrl+K O` | Go to Symbol in File… | `nav.gotoSymbol` |
| `Ctrl+K H` | Hex View | `view.hex` |
| `Ctrl+]` | Indent | `editor.action.indentLines` |
| `Ctrl+Shift+Enter` | Insert Line Above | `editor.action.insertLineBefore` |
| `Ctrl+Enter` | Insert Line Below | `editor.action.insertLineAfter` |
| `Ctrl+Shift+J` | Join Lines | `text.joinLines` |
| `Ctrl+K Ctrl+S` | Keyboard Shortcuts | `workbench.keybindings` |
| `Ctrl+K Ctrl+L` | Lines | `edit.transposeLines` |
| `Ctrl+U` | lowercase | `text.lower` |
| `Shift+F12` | lsp.references | `lsp.references` |
| `F2` | lsp.rename | `lsp.rename` |
| `Ctrl+K P` | Markdown / HTML Preview | `view.preview` |
| `Alt+Down` | Move Line Down | `editor.action.moveLinesDownAction` |
| `Ctrl+Shift+Down` | Move Line Down | `editor.action.moveLinesDownAction` |
| `Alt+Up` | Move Line Up | `editor.action.moveLinesUpAction` |
| `Ctrl+Shift+Up` | Move Line Up | `editor.action.moveLinesUpAction` |
| `Alt+Left` | Navigate Back | `nav.back` |
| `Alt+Right` | Navigate Forward | `nav.forward` |
| `Ctrl+N` | New File | `file.new` |
| `Ctrl+K N` | New from Template… | `file.newFromTemplate` |
| `F2` | Next Bookmark | `bookmark.next` |
| `Ctrl+PageDown` | Next Document | `workbench.nextTab` |
| `Ctrl+O` | Open File… | `file.open` |
| `Ctrl+K Ctrl+O` | Open Folder… | `file.openFolder` |
| `Ctrl+[` | Outdent | `editor.action.outdentLines` |
| `Ctrl+Shift+O` | Outline / Function List | `view.outline` |
| `Ctrl+Shift+V` | Paste from History… | `edit.pasteFromHistory` |
| `Alt+F12` | Peek Definition | `editor.action.peekDefinition` |
| `Ctrl+Shift+M` | Play Macro | `macro.play` |
| `Ctrl+K Ctrl+Shift+M` | Play Macro to End of File | `macro.playToEnd` |
| `Shift+F2` | Previous Bookmark | `bookmark.prev` |
| `Ctrl+PageUp` | Previous Document | `workbench.prevTab` |
| `Ctrl+P` | Quick Open… | `workbench.quickOpen` |
| `Ctrl+Y` | Redo | `edit.redo` |
| `Ctrl+Shift+Z` | Redo | `edit.redo` |
| `Ctrl+K Ctrl+P` | Reflow to Wrap Column | `text.reflowParagraph` |
| `Ctrl+Shift+T` | Reopen Closed File | `file.reopenClosed` |
| `Ctrl+H` | Replace | `editor.action.startFindReplaceAction` |
| `Ctrl+Shift+H` | Replace in Files… | `search.replaceInFiles` |
| `Ctrl+0` | Reset Zoom | `view.zoomReset` |
| `Ctrl+Shift+F5` | Restart Debugging | `debug.restart` |
| `Ctrl+1` | Run User Tool 1 | `tools.run1` |
| `Ctrl+2` | Run User Tool 2 | `tools.run2` |
| `Ctrl+3` | Run User Tool 3 | `tools.run3` |
| `Ctrl+4` | Run User Tool 4 | `tools.run4` |
| `Ctrl+K R` | Run User Tool… | `tools.run` |
| `Ctrl+S` | Save | `file.save` |
| `Ctrl+K S` | Save All | `file.saveAll` |
| `Ctrl+Shift+S` | Save As… | `file.saveAs` |
| `Ctrl+A` | Select All | `edit.selectAll` |
| `Ctrl+Shift+L` | Select All Occurrences | `editor.action.selectHighlights` |
| `Ctrl+L` | Select Line | `editor.action.expandLineSelection` |
| `Ctrl+,` | Settings | `workbench.openSettings` |
| `Ctrl+K Ctrl+Shift+S` | Sort Lines… | `text.sortDialog` |
| `Ctrl+\` | Split Editor | `view.split` |
| `Ctrl+Shift+R` | Start/Stop Macro Recording | `macro.toggleRecording` |
| `F11` | Step Into | `debug.stepInto` |
| `Shift+F11` | Step Out | `debug.stepOut` |
| `F10` | Step Over | `debug.stepOver` |
| `Shift+F5` | Stop Debugging | `debug.stop` |
| `Ctrl+Shift+Tab` | Switch Document (backwards) | `workbench.switchDocumentBack` |
| `Ctrl+Tab` | Switch Document… | `workbench.switchDocument` |
| `Ctrl+K Y` | Synchronized Scrolling | `view.syncScroll` |
| `Shift+Alt+A` | Toggle Block Comment | `editor.action.blockComment` |
| `Ctrl+F2` | Toggle Bookmark | `bookmark.toggle` |
| `F9` | Toggle Breakpoint | `debug.toggleBreakpoint` |
| `Ctrl+/` | Toggle Line Comment | `editor.action.commentLine` |
| `Insert` | Toggle Overtype | `edit.toggleOvertype` |
| `Ctrl+J` | Toggle Panel | `view.togglePanel` |
| `Ctrl+B` | Toggle Side Bar | `view.toggleSidebar` |
| `Ctrl+`` | Toggle Terminal | `terminal.toggle` |
| `Ctrl+Space` | Trigger Suggestions | `editor.action.triggerSuggest` |
| `Ctrl+Z` | Undo | `edit.undo` |
| `Ctrl+Shift+]` | Unfold | `editor.unfold` |
| `Ctrl+K Ctrl+J` | Unfold All | `editor.unfoldAll` |
| `Ctrl+Shift+U` | UPPERCASE | `text.upper` |
| `Alt+Z` | Word Wrap | `view.wordWrap` |
| `Ctrl+K Ctrl+T` | Words | `edit.transposeWords` |
| `Ctrl+=` | Zoom In | `view.zoomIn` |
| `Ctrl+Shift+=` | Zoom In | `view.zoomIn` |
| `Ctrl+-` | Zoom Out | `view.zoomOut` |

**Mouse:** Ctrl+Click on a Java type, method or field jumps to its declaration (hover with Ctrl to peek). Alt+Click adds a cursor. Alt+Shift+drag makes a column selection (or turn on Block Select Mode with Alt+Shift+B to make plain drags rectangular). Click the glyph margin to toggle a breakpoint; Ctrl+Click it to toggle a bookmark. Ctrl+mouse wheel zooms.
