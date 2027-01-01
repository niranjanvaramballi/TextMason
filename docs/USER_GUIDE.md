# TextMason — User Guide

## Getting around
- **Command Palette** `Ctrl+Shift+P` (or `F1`) runs any command. **Quick Open** `Ctrl+P` finds files in the open folder; type `:120` to jump to a line or `@` for symbols.
- **Side bar views** (left icons): Explorer, Search, Outline / Function List, Clip Library, Macros & Tools. `Ctrl+B` hides the side bar, `Ctrl+J` the bottom panel.
- **Split** `Ctrl+\`. The second group starts as a *clone* of the current document: both panes edit the same text live. `Ctrl+K Y` synchronises scrolling.
- **Switch documents** with `Ctrl+Tab` (most recently used first).
- **Session**: the open folder, tabs, split layout and carets come back on restart. Unsaved changes, including untitled documents, are kept automatically ("hot exit"), so closing never asks you to save. If a file changed on disk while you had unsaved edits, TextMason shows a banner with a **Compare** button.

## Java: Ctrl+Click navigation
Open the project folder (`Ctrl+K Ctrl+O`). TextMason indexes all `.java` files in the background (status bar: *Java: N files*). Then:
- **Ctrl+hover** underlines a class, method, field or variable and shows a peek of its declaration.
- **Ctrl+Click** or **F12** opens the declaring file at the declaration; **Alt+F12** peeks inline.
- **Alt+Left / Alt+Right** go back and forward.
- Resolution follows Java's rules: nested types, explicit imports, same package, wildcard imports, then a unique name anywhere in the workspace. Several candidates → a picker. Members resolve through `this.x`, `Type.x`, and `variable.x` (using the variable's declared type).
- JDK and library classes are outside the workspace, so TextMason does not guess for them. Full semantic navigation (inheritance, overloads, library sources, Find Usages) is planned through a Java language server in the next release.
- **Tools → Rebuild Java Index** if you changed many files outside TextMason. The index is cached, so later startups are fast.

## Encodings and line endings
- TextMason detects BOMs, UTF-8, UTF-16 without BOM, and falls back to Windows-1252 (setting `files.fallbackEncoding`).
- Click the encoding in the status bar to **Reopen with Encoding** or **Save with Encoding** (28 encodings). Click the EOL item to convert to CRLF, LF or CR.
- If a file does not decode cleanly, it opens **read-only** with a banner, so a save can never damage bytes you cannot see. You can reopen it with another encoding, view it as hex, or choose *Edit anyway*.
- If you type characters the file's encoding cannot store, TextMason asks whether to save as UTF-8 or replace them with `?`.
- `.editorconfig` files are honoured (indentation, EOL, charset, trimming, final newline).

## Large and binary files
- Files over 32 MB (setting `files.largeFileThresholdMB`) open in the **Large File Viewer**. It shows the first page immediately, counts lines in the background, and supports *Go to line* and *Search* without loading the file into memory.
- Binary files open in **Hex View** (`Ctrl+K H` toggles hex/text for any file).

## Column (block) editing
- `Alt+Shift`+drag, or `Shift+Alt+arrow keys`, makes a rectangular selection. **Block Select Mode** (`Alt+Shift+B`, status bar *BLOCK*) makes plain drags and Shift+arrows rectangular. Typing edits every line of the block.
- **Column Editor** (`Alt+C`) inserts text or a number sequence (start, step, padding, decimal/hex/octal/binary) down a column.

## Search
The Search view has three scopes: **Current document**, **All open documents**, and **Folder** (Find in Files).
- Toggles: `Aa` match case, `ab` whole word, `.*` regular expression (multi-line, lookbehind, named groups), `\n` extended escapes (`\n \r \t \0 \xHH \uHHHH`).
- Replacement: `$1` or `\1` for groups, `\U…\E` / `\L…\E` to change case.
- **Bookmark Lines** marks every matching line. Then use **Search → Bookmarks** to copy, cut or delete the marked (or unmarked) lines in one undo step.
- Find in Files accepts globs (`*.java, src/**/*.ts`), honours `.gitignore`, skips binaries, and expands `%VAR%` / `$VAR` in the folder field. Results stream into the **Results** panel; click a hit to jump to it.
- Replace in Files asks for confirmation. Open files change as undoable edits. Closed files are saved with their original encoding and line endings, and the previous version is kept in the Backups folder.

## Macros
`Ctrl+Shift+R` starts and stops recording (status bar: *REC*). `Ctrl+Shift+M` plays; **Tools → Play Macro to End of File** repeats until the caret stops moving. **Save Recorded Macro** stores it by name and creates a command `macro.run.<name>` you can bind to a key in Keyboard Shortcuts. Typing, cursor movement, deletes and all TextMason commands are recorded.

## Clip Library and clipboard history
- The Clip Library holds named snippets in groups. Double-click to insert. `$SEL$` is replaced by the current selection (e.g. `<b>$SEL$</b>`); `$CARET$` marks where the caret goes. Use the **+** button to add the selection as a clip.
- `Ctrl+Shift+V` pastes from the last 30 copied texts.
- Language-aware snippets with tab stops live in **Edit Snippets** (`snippets.json`).

## User tools (compilers, scripts, filters)
**Tools → Configure User Tools** opens `tools.json`:
```json
{ "tools": [
  { "id": "python", "name": "Run Python file", "command": "python \"$(FilePath)\"", "cwd": "$(FileDir)", "action": "output", "saveFirst": true },
  { "id": "awk2", "name": "Second column", "command": "awk \"{print $2}\"", "action": "filter" }
] }
```
- Argument macros: `$(FilePath) $(FileDir) $(FileName) $(FileNameNoExt) $(FileExt) $(CurLine) $(CurCol) $(CurWord) $(SelText) $(CurLineText) $(WorkspaceDir)`.
- Actions: `output` (Output panel), `newdoc` (output into a new document), `filter` (selection → stdin, stdout replaces the selection), `none`.
- Output lines like `file.py:12:5`, `File.cs(10,3):` or `File "x.py", line 7` are clickable. Set `tools.outputPattern` for a custom regex (groups: file, line, column).
- The first four tools run with `Ctrl+1` … `Ctrl+4`.

## User Defined Languages
**Language → Define Your Language** opens `languages.json`. Save to apply.
```json
{ "languages": [{
  "id": "mylang", "name": "My Language", "extensions": [".my"], "firstLine": "^#!.*mylang",
  "caseInsensitive": true,
  "keywords": { "keyword": ["if", "then", "end"], "type": ["int", "text"], "builtin": ["print"], "constant": ["true", "false"] },
  "operators": ["=", "+", "-"], "lineComment": "//", "blockComment": ["/*", "*/"],
  "strings": ["\"", "'"], "escape": "\\",
  "numbers": { "hexPrefix": "0x", "binPrefix": "0b", "suffixes": ["L"] },
  "folding": [["if", "end"], ["{", "}"]]
}] }
```

## Terminal and tools panel
`` Ctrl+` `` opens the **Basic** terminal (cmd.exe on Windows, your login shell on macOS/Linux). It is line-based: type a command and press Enter. Full-screen programs need a real terminal. **Open in External Terminal** launches Windows Terminal (or cmd) or Terminal.app in the current folder. A full terminal emulator is planned for the next release.

## Preview, compare, print
- `Ctrl+K P` previews Markdown live to the side; an HTML page opens in your browser as last saved.
- `Ctrl+K D` compares the document with the saved file; `Ctrl+K C` compares any two documents (inline or side by side, ignore whitespace, next/previous difference).
- **File → Print** prints the whole document with syntax colours and line numbers.

## Settings and backup
- **Settings…** (`Ctrl+,`) covers common options. Everything else is in **Open Settings (JSON)**.
- **Tools → Back Up Settings…** exports settings, keybindings, macros, clips, tools, snippets and languages to one file; **Restore Settings…** imports it.
