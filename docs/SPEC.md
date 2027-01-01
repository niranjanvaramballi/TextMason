# TextMason — Software Requirements Specification

> Written for version 0.1.0, which was built on Electron. Requirements and test IDs still apply; the code is now Rust: the app in `native/`, the services in `crates/`. Mentions of Monaco, `src/` and npm describe the old app. Today's acceptance tests are in [native/UAT-MAP.md](native/UAT-MAP.md).

| Field | Value |
|---|---|
| Document | SRS for "TextMason" |
| Version | 1.1 (v1.0 baselined after BA + Tech Architect review — see §12 and docs/reviews/; v1.1 renames the product to TextMason) |
| Date | 2026-12-09 |
| Target platform | Windows 10/11 x64 and ARM64 (primary); macOS/Linux (secondary, best effort) |
| Delivery form | Electron desktop application, source repository built locally |
| Status | APPROVED FOR BUILD (P1) |

---

## 1. Purpose and vision

TextMason is one desktop editor that brings together the feature sets developers rely on across four popular tools:

| Reference product | What users value it for | Source tag |
|---|---|---|
| Visual Studio Code (1.148, Nov 2026) | Command palette, workspaces, split editors, integrated terminal, diff editor, settings-as-JSON, extensibility, language intelligence | **VSC** |
| Notepad++ (8.9.x, 2026) | Lightweight speed, many languages, User Defined Languages, clone view of one document in two panes, macros, document map, function list, column mode, encoding tools | **NPP** |
| TextPad (9.9.x, 2025-26) | Huge-file editing, block select, clip libraries, clipboard history, keystroke macros, multi-key sort, file compare, Find-in-Files hyperlinks, Python/PHP/awk scripting, workspaces | **TP** |
| EditPlus (6.1, 2025-26) | Cliptext window, user tools with output capture and "run as text filter", built-in browser preview, hex viewer, document templates, FTP/SFTP, HTML toolbar, Emmet, ctags | **EP** |

The goal is **functional parity by capability**, not visual or textual imitation of any product (see §3).

## 2. Scope and phasing

"All features of all four products" includes very large subsystems (debugger, extension marketplace, remote development, AI agents). To keep delivery honest, each requirement carries a phase:

| Phase | Meaning |
|---|---|
| **P1 (MVP)** | Built in this delivery. Must work end-to-end. |
| **P2** | Next release. Architecture must leave room for it now. |
| **P3** | Later / optional. Recorded so nothing from the reference set is lost. |

Priority uses MoSCoW: **M**ust, **S**hould, **C**ould, **W**on't-this-release.

## 3. Intellectual property and copyright rules (binding)

These rules apply to the spec, the code, the UI text, the icons and the documentation. *(This is an engineering policy, not legal advice; a trademark search and legal review are required before any public release.)*

| ID | Rule |
|---|---|
| IP-01 | **Clean-room implementation.** No source code is copied from Notepad++ (GPL-3.0), TextPad or EditPlus (proprietary), or from the VS Code product. Contributors must not read Notepad++ source or decompile/reverse-engineer TextPad or EditPlus, and must respect those products' EULAs. Features are re-implemented from public descriptions of *what* they do (release notes, feature pages). Copyright protects expression rather than functionality, but patents and licence terms can still apply, so novel-looking features get a legal check before release. AI-generated code must be original output reviewed by a human, never pasted from other products. |
| IP-02 | **Permissive dependencies only.** Allowed licenses for npm dependencies: MIT, BSD-2/3, Apache-2.0, ISC, 0BSD, CC0-1.0, Unlicense, BlueOak-1.0.0, Python-2.0, CC-BY-3.0/4.0 (attribution), OFL-1.1 (fonts). No GPL/AGPL/LGPL npm packages (e.g. jschardet is excluded). **Documented exceptions:** (a) the Electron runtime, which bundles Chromium components including LGPL-2.1 FFmpeg as a dynamically-linked library — shipped unmodified with its own license files; (b) Monaco's internal `codicon` glyph font (CC-BY-4.0), used only inside the editor component's own widgets, with attribution. CI runs `npm run license-check`. |
| IP-03 | Monaco Editor (MIT, © Microsoft) is used as an npm dependency with its license notice preserved in `THIRD_PARTY_NOTICES.md`. Using an MIT library is not copying the VS Code product. |
| IP-04 | **No trademarks in branding.** The product name, icon, splash, menus and marketing must not use "Visual Studio", "VS Code", "Notepad++", "TextPad", "EditPlus" or their logos. Reference names may appear only in internal docs for traceability (nominative use). |
| IP-05 | **Original UI text and help.** Menu labels use generic industry terms ("Find in Files", "Column Selection", "Split Editor"). No help text, tooltips, dialogs, screenshots or documentation is copied. |
| IP-06 | **Original assets.** TextMason's own UI icons (activity bar, toolbar, app icon) are drawn in-house as inline SVG. No product icons, themes or color schemes are copied verbatim; built-in themes are original palettes. (Exception IP-02b covers Monaco's internal widget glyphs.) |
| IP-07 | **Interoperability is allowed, copying data files is not.** TextMason may read open/standard formats (`.editorconfig`, ctags output, TextMate-style grammars authored by us). It does not bundle other products' syntax files, UDL files, clip libraries or theme files. Import of a user's *own* files may be added in P2. |
| IP-08 | Default keybindings follow common, functional industry conventions (Ctrl+S, Ctrl+F, Ctrl+Shift+P, Alt+drag). Keybindings are user-remappable. |
| IP-09 | `THIRD_PARTY_NOTICES.md` lists every bundled dependency and its license; generated at build time. |

## 4. Stakeholders and personas

| Persona | Needs |
|---|---|
| **Power text wrangler** (ops, data, QA) | Opens multi-GB logs, regex across folders, column edits, sort, dedupe, macros |
| **Web developer** | HTML/CSS/JS editing, live preview, Emmet-style shortcuts, snippets, terminal |
| **Polyglot developer** | Many languages, split views, diff, Git, command palette, settings sync |
| **Legacy-file maintainer** | Encodings (ANSI code pages, UTF-16), line endings, hex view, fixed-width data |

## 5. Feature inventory and functional requirements

Format: **ID — Requirement** · Sources · Priority · Phase. Acceptance criteria (AC) are given for every P1 item.

### 5.1 Documents, files and sessions

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-F01 | Tabbed multi-document editing; tabs show dirty marker, close button, full path on hover; drag to reorder. | ALL | M | P1 |
| FR-F02 | New / Open (multi-select) / Save / Save As / Save All / Close / Close All / Close Others / Reopen Closed. | ALL | M | P1 |
| FR-F03 | Recent files and recent folders lists (configurable size, failed entries moved to end rather than deleted). | ALL, TP 9.9 | M | P1 |
| FR-F04 | Open a folder as workspace; tree explorer with create/rename/delete file & folder, reveal in OS explorer, copy path. | VSC, NPP, EP, TP | M | P1 |
| FR-F05 | Session restore: reopen last files, caret positions, split layout and folder on start. | ALL | M | P1 |
| FR-F06 | Hot exit: a per-document journal of unsaved buffers (including untitled) flushed 1 s after typing pauses, so nothing is lost on close or crash; on restore, if the disk file changed since the journal, show a compare. Optional autosave-to-disk (after delay / on focus loss) is a separate setting. | VSC, NPP, TP 9.4 | M | P1 |
| FR-F07 | External change detection: prompt to reload when a file changes on disk; auto-reload if buffer is clean (setting); warn on delete. | ALL | M | P1 |
| FR-F08 | Drag & drop files/folders onto the window to open. | ALL | M | P1 |
| FR-F09 | Command-line: `textmason file1 file2:line:col folder`; single instance by default, opening into existing window; `--new-window` option. | ALL, EP 5.5 | S | P1 |
| FR-F10 | Document templates for new files (user-editable template folder). | EP | S | P1 |
| FR-F11 | Named workspaces/projects (save/load a set of files + folders). | TP, EP, VSC | S | P2 |
| FR-F12 | Windows Explorer "Open with TextMason" context menu and file associations via installer. | NPP, TP, EP | S | P2 |
| FR-F13 | Remote files over FTP / FTPS / SFTP (open, save, browse, upload). | EP | S | P2 |
| FR-F14 | Print and print preview with header/footer, line numbers. | ALL | C | P1 |
| FR-F15 | Read-only toggle; file properties (size, dates, encoding). | NPP, TP | C | P1 |

AC (P1): open 20 files → restart app → all 20 reopen with same active tab and caret; kill the process with an unsaved untitled buffer → relaunch restores its text; modify an open clean file externally → content reloads within 2 s.

### 5.2 Encoding and line endings

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-E01 | Detect encoding on open: BOM (UTF-8/16LE/16BE), UTF-8 validity, else configurable fallback (default Windows-1252). | ALL | M | P1 |
| FR-E02 | Show encoding in status bar; "Reopen with Encoding" and "Save with Encoding" (UTF-8, UTF-8 BOM, UTF-16 LE/BE, Windows-125x, ISO-8859-x, Shift-JIS, GBK, EUC-KR, Big5, KOI8-R…). | NPP, TP, EP, VSC | M | P1 |
| FR-E03 | Detect, display and convert line endings (CRLF / LF / CR); default for new files configurable. | ALL | M | P1 |
| FR-E04 | Per-file-type default encoding. | EP 4.3 | C | P2 |
| FR-E05 | Honour `.editorconfig` (indent style/size, EOL, charset, trim trailing whitespace, final newline). | TP 9.3, VSC | S | P1 |

AC: a UTF-16LE BOM file round-trips byte-identical; a Windows-1252 file containing "é" displays correctly and saves back identically; converting CRLF→LF then saving changes only line endings.

### 5.3 Editing core

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-ED01 | Unlimited undo/redo; undo restores selection; "Undo to last save". | ALL, EP 5.1, TP 9.6 | M | P1 |
| FR-ED02 | Multi-cursor: Alt+Click, Ctrl+Alt+Up/Down, select next occurrence (Ctrl+D), select all occurrences. | VSC, NPP, EP 5.0/6.1 | M | P1 |
| FR-ED03 | Column/block selection by Alt+drag and Shift+Alt+arrows, plus a **Block Select Mode** toggle where plain drag/shift-arrow selects rectangles; typing in a block edits all lines. | TP, NPP, EP | M | P1 |
| FR-ED04 | Column editor: insert text or incrementing numbers (start, step, padding, dec/hex/oct/bin) down a column selection. | NPP | S | P1 |
| FR-ED05 | Auto-indent, smart indent, block indent/outdent (Tab/Shift+Tab), tabs vs spaces, indent size; auto-indent on paste (setting). | ALL, EP 4.0 | M | P1 |
| FR-ED06 | Line operations: duplicate line/selection, delete line, move line up/down, join lines, join with spaces, split lines at width, insert blank line above/below, transpose characters/lines. | ALL, TP 9.6/9.9, EP 5.2 | M | P1 |
| FR-ED07 | Comment/uncomment line and block per language. | VSC, NPP | M | P1 |
| FR-ED08 | Brace matching & jump to bracket; auto-close brackets/quotes; matching-tag highlight and auto-rename of paired HTML tag. | ALL, EP 5.3 | M | P1 |
| FR-ED09 | Code folding by syntax and by indentation; fold all / unfold all / fold level N. | ALL, EP | M | P1 |
| FR-ED10 | Word wrap toggle; wrap at column; visible whitespace and EOL markers; indent guides; column rulers (up to 20). | ALL, EP 4.2 | M | P1 |
| FR-ED11 | Zoom in/out/reset per window (Ctrl+wheel). | ALL | M | P1 |
| FR-ED12 | Auto-completion: words in document, language keywords, user completion lists; snippet expansion with tab stops. | ALL | M | P1 |
| FR-ED13 | Emmet-style HTML/CSS abbreviation expansion. | EP, VSC | S | P2 |
| FR-ED14 | Go to line (and line:column); go to matching bracket; go to last edit location; navigation back/forward. | ALL | M | P1 |
| FR-ED15 | Bookmarks: toggle, next/previous, clear; mark all lines matching search; **delete / copy / cut bookmarked lines and unmarked lines**; inverse bookmarks. | NPP, TP, EP 4.1 | M | P1 |
| FR-ED16 | Insert date/time, insert file contents, insert special character (picker). | TP, EP | C | P1 |
| FR-ED17 | Overwrite (insert) mode toggle shown in status bar. | ALL | S | P1 |
| FR-ED18 | Spell check with user dictionary, multiple languages. | TP, EP, NPP-plugin | S | P2 |
| FR-ED19 | Drag-and-drop text within and between documents. | ALL | M | P1 |

AC: Block Select Mode on → drag selects a rectangle across 10 lines → typing "x" inserts on all 10; Column editor fills 1..100 with step 1, zero-padded to 3; bookmark all lines matching `ERROR` in a 10 000-line file and delete them in one undo step.

### 5.4 Text transformation tools

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-T01 | Case: UPPER, lower, Title, Sentence, iNVERT. | ALL | M | P1 |
| FR-T02 | Sort lines: asc/desc, case-sensitive/insensitive, numeric, by up to 3 keys (column range or delimited field), unique-only option; sort selection or whole file. | TP, NPP, EP | M | P1 |
| FR-T03 | Remove duplicate lines (consecutive / all), delete blank lines (incl. whitespace-only), trim leading/trailing/both whitespace, reverse lines, shuffle. | NPP, EP 5.0/5.3 | M | P1 |
| FR-T04 | Tabs→spaces, spaces→tabs (leading only / all). | ALL | M | P1 |
| FR-T05 | Encode/decode: Base64, URL (selective/full), HTML entities, JSON escape/unescape. | EP 4.0–5.4, NPP-plugin | S | P1 |
| FR-T06 | JSON pretty-print / minify; XML pretty-print. | EP 4.1, NPP-plugin | S | P1 |
| FR-T07 | Align on "=" (or any user string) across selected lines. | EP 5.1 | C | P1 |
| FR-T08 | Hash selection (MD5, SHA-1, SHA-256) to clipboard. | NPP | C | P1 |
| FR-T09 | Paste with regex filter (transform clipboard via find/replace before pasting). | EP 5.4 | C | P2 |
| FR-T10 | Format document via language formatter. | VSC | S | P2 |

AC: Sorting 100 000 lines by field 2 (comma-delimited), numeric, completes < 2 s and is one undo step.

### 5.5 Search

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-S01 | Find/Replace in document: match case, whole word, regex (JS/ECMAScript + named groups, lookbehind), multi-line regex, in-selection, wrap-around, `\n \t \x \u` escapes ("extended" mode), backreferences in replace, case-changing replace (`\U \L \E`). | ALL | M | P1 |
| FR-S02 | Incremental search highlights, match count, "Find All in current document" listing every hit in results panel. | NPP, EP 5.4 | M | P1 |
| FR-S03 | Find in Files: folder, include/exclude globs, regex, case, whole word, honour `.gitignore` (setting), skip binary, environment variables in folder field; streaming results; cancellable. | ALL, EP 5.4 | M | P1 |
| FR-S04 | Results panel with **hypertext jump** to file:line:col; results-only view (matching text only). | TP, EP 5.1 | M | P1 |
| FR-S05 | Replace in Files with preview and confirmation; creates undo-able edits for open files, writes closed files. | VSC, NPP, TP | S | P1 |
| FR-S06 | Search history dropdowns (manageable list). | TP 9.1 | S | P1 |
| FR-S07 | Regex builder/helper with live test against current line. | TP 9.1 | C | P2 |
| FR-S08 | Mark (highlight) all occurrences with up to 5 styles. | NPP | C | P2 |

AC: Find in Files for `TODO` over a 50 000-file repo streams first result < 1 s and UI remains responsive; clicking a result opens the file at the exact line.

### 5.6 Views, layout and navigation

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-V01 | Split editor (side-by-side and stacked), at least 2 groups in P1, N in P2; move/copy tab to other group. | VSC, NPP | M | P1 |
| FR-V02 | **Clone view**: same document open in two panes with live sync (single model). | NPP, TP | M | P1 |
| FR-V03 | Synchronized vertical/horizontal scrolling between the two panes. | NPP, TP | S | P1 |
| FR-V04 | Document map / minimap. | NPP, VSC | M | P1 |
| FR-V05 | Function list / outline: symbols per language from regex rules; click to navigate; filter box. | NPP, EP | M | P1 |
| FR-V06 | Command palette (all commands, with shortcuts shown) and Quick Open file finder (fuzzy). | VSC, TP 9.6 (Quick Open) | M | P1 |
| FR-V07 | Document switcher: Ctrl+Tab MRU switcher; window/document list panel. | TP 9.1, EP | M | P1 |
| FR-V08 | Status bar: line, column, selection length/lines, encoding, EOL, language, indentation, insert/overwrite, zoom. | ALL | M | P1 |
| FR-V09 | Distraction-free / full screen; always on top; toggle side bar, panel, toolbar, status bar. | NPP, EP 5.6 | S | P1 |
| FR-V10 | Breadcrumbs. | VSC | C | P2 |
| FR-V11 | Vertical tabs / tab wrapping. | NPP | C | P3 |

### 5.7 Language support

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-L01 | Syntax highlighting for ≥ 70 languages out of the box. | ALL | M | P1 |
| FR-L02 | Auto language detection by extension, filename, and first-line patterns (shebang, `<?xml`, regex-configurable). | ALL, EP 5.1 | M | P1 |
| FR-L03 | **User Defined Languages** from a JSON definition (keywords ×4 groups, operators, line/block comments, strings, numbers incl. hex/bin prefixes and suffixes, folding markers, extensions); live reload. | NPP, EP, TP 9.9 | M | P1 |
| FR-L04 | Language Server Protocol client (completion, hover, go-to-definition, diagnostics, rename). | VSC | S | P2 |
| FR-L05 | ctags-based go-to-definition and symbol suggestions. | EP 6.1 | C | P2 |
| FR-L06 | Built-in JS/TS/JSON/CSS/HTML language intelligence. | VSC | M | P1 |
| FR-L07 | **Ctrl+Click navigation for Java (IntelliJ-style)**: holding Ctrl underlines a type name under the mouse; Ctrl+Click (or F12) opens the file declaring that class/interface/enum/record/annotation at the declaration line. Resolution order: (1) types declared in the current file incl. nested, (2) explicit `import a.b.Name;`, (3) same package, (4) wildcard `import a.b.*;`, (5) unique simple-name match anywhere in the workspace; several candidates → picker. Also resolves members (fields/methods) declared in the current file and `Type.member` where Type resolves. Ctrl+hover shows a peek of the declaration. Back/forward with Alt+Left/Alt+Right. Works without a JDK or language server, using a workspace Java symbol index that updates on file save/change. | User request (IntelliJ) | M | P1 |
| FR-L08 | Full semantic Java navigation (inheritance, overloads, library sources, Find Usages, Go to Implementation) via a Java language server (jdtls) over LSP. | User request | S | P2 |

### 5.8 Macros, snippets, clips and scripting

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-M01 | Keystroke/command macro record, stop, playback, playback N times / until end of file. | ALL | M | P1 |
| FR-M02 | Save named macros (≥ 16), assign shortcut, view/edit recorded steps. | TP, EP 6.1, NPP | M | P1 |
| FR-M03 | **Clip library** panel (TextPad clip library / EditPlus cliptext): groups of named clips, double-click inserts, clips may wrap selection (`$SEL$`) and contain caret marker (`$CARET$`); import/export JSON. | TP, EP | M | P1 |
| FR-M04 | Clipboard history (last 30 entries), paste from history picker. | TP | M | P1 |
| FR-M05 | User snippets with tab stops per language (JSON). | VSC | S | P1 |
| FR-M06 | Scripting: run a user JavaScript against the document via a documented `textmason` API (get/set text, selection, run command). | TP 9.5, NPP-plugins | S | P2 |
| FR-M07 | Scripting via external interpreters (Python, PHP, awk) using user tools as text filters (§5.9). | TP 9.5, EP | M | P1 |

AC: Record "Home, type `// `, Down" → play until end of file comments every line; clip `<b>$SEL$</b>` wraps the current selection.

### 5.9 Tools, terminal and integration

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-X01 | **User tools**: named external commands with argument macros (`$(FilePath) $(FileDir) $(FileName) $(FileNameNoExt) $(CurLine) $(CurCol) $(CurWord) $(SelText) $(WorkspaceDir)`), working dir, save-before-run, shortcut. | EP, TP, NPP | M | P1 |
| FR-X02 | Tool actions: capture output to Output panel; capture to new document; **run as text filter** (selection→stdin, stdout replaces selection); no capture. | EP 5.1/5.4, TP | M | P1 |
| FR-X03 | Output panel parses `file(line[,col])` / `file:line:col` with a configurable regex and makes lines clickable (compiler integration). | TP, EP | M | P1 |
| FR-X04 | Integrated terminal panel with multiple shells (cmd, PowerShell, bash). **P1: "Basic" pipe-based terminal** (line input, colour passthrough, clearly labelled Basic) plus **Open in External Terminal** (Windows Terminal → cmd fallback; Terminal.app on macOS). **P2: true PTY** via prebuilt node-pty (MIT, ConPTY) in a utility process. | VSC | S | P1 basic / P2 PTY |
| FR-X05 | Preview: Markdown preview and HTML preview pane (sandboxed, live refresh); open in external browser. | EP, VSC | S | P1 |
| FR-X06 | Git: status decorations in explorer, diff against HEAD, stage/commit/push/pull, branch switch (via git CLI). | VSC, EP 5.4 | S | P2 |
| FR-X07 | Debugger via Debug Adapter Protocol. | VSC | C | P3 |
| FR-X08 | Task runner (`tasks.json`-style). | VSC | C | P2 |
| FR-X09 | Text-to-speech of selection. | EP | C | P3 |
| FR-X10 | AI assistant / agent integration (pluggable provider, opt-in, off by default). | VSC | C | P3 |

### 5.10 Compare and binary

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-C01 | Compare two documents (open tabs or files) side-by-side with inline/side-by-side toggle, next/prev difference, ignore whitespace. | TP 9.4, NPP-plugin, VSC | M | P1 |
| FR-C02 | Compare with saved version on disk. | VSC | S | P1 |
| FR-C03 | Hex view of any file: offset / hex / ASCII columns, go to offset, toggle hex↔text with one command; read-only in P1. | EP, NPP-plugin | M | P1 |
| FR-C04 | Hex editing (overwrite bytes, save). | EP | S | P2 |
| FR-C05 | Folder compare. | — | C | P3 |

### 5.11 Customisation, settings and extensibility

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-K01 | Settings stored as JSON (user-level), with a Settings UI for common options; changes apply live. | VSC | M | P1 |
| FR-K02 | Keybindings: view all, remap, reset, detect conflicts; stored as JSON. | ALL | M | P1 |
| FR-K03 | Themes: Original dark, light and high-contrast themes; follow OS theme; user theme JSON. | ALL | M | P1 |
| FR-K04 | Font family/size/ligatures, cursor style/blink, line height. | ALL | M | P1 |
| FR-K05 | Backup / restore of all settings, macros, clips, UDLs as a single file. | TP 9.8 | S | P1 |
| FR-K06 | Plugin/extension API (sandboxed, versioned) with local install from folder. | VSC, NPP | S | P2 |
| FR-K07 | UI localisation framework (strings externalised; English shipped). | NPP, TP | S | P1 framework / P2 translations |
| FR-K08 | Settings sync across machines. | VSC | C | P3 |
| FR-K09 | Customisable toolbar (show/hide, choose buttons). | NPP, TP, EP | C | P2 |

### 5.12 Large files

| ID | Requirement | Src | Pri | Ph |
|---|---|---|---|---|
| FR-B01 | Files up to the Large-File threshold (setting, default 32 MB) open in the full editor; heavy features (folding, minimap, tokenisation beyond viewport) auto-disable above 10 MB. Text moves between processes in ≤ 4 MB chunks. | ALL | M | P1 |
| FR-B02 | Files above the threshold open in the **Large File Viewer**: custom virtualised, read-only view reading byte ranges, sparse line checkpoints built in the background with progress, search and go-to-line (estimated until indexed). Never creates an editor model. | TP, NPP | M | P1 |
| FR-B03 | Large file editing beyond 50 MB (piece-table on disk). | TP | S | P3 |

AC: a 2 GB log shows its first page in < 1 s with < 300 MB memory growth; the line index completes in the background with progress; go-to-line is exact once indexed; search streams results.

AC (FR-L07): in a Maven-layout workspace, Ctrl+Click on `OrderService` in `new OrderService()` opens `src/main/java/com/acme/order/OrderService.java` at the `class OrderService` line; with two `Util` classes, the one matching the explicit import wins; Alt+Left returns to the original caret; index of 10 000 Java files builds in < 5 s in the background.

## 6. Non-functional requirements

| ID | Requirement |
|---|---|
| NFR-01 Performance | Cold start to editable window ≤ 2.5 s on a mid-range 2022 laptop; keystroke-to-paint ≤ 16 ms on 10 MB files; tab switch ≤ 50 ms. |
| NFR-02 Memory | Idle with 10 small files ≤ 350 MB (Electron baseline acknowledged). |
| NFR-03 Reliability | No data loss on crash: unsaved content journaled ≤ 2 s after the last keystroke. **Safe save**: keep a copy of the previous on-disk bytes in the backup folder, then write in place (open r+, write, truncate, fsync), retrying EBUSY/EPERM 3× with backoff before telling the user. This preserves ACLs, hard links, symlinks, hidden/system attributes. Temp+rename is used only for new files. Read-only files prompt before the attribute is cleared. |
| NFR-04 Security | Renderer: `contextIsolation: true`, `nodeIntegration: false`, `sandbox: true`, strict CSP; all file/process access through a typed, allow-listed preload IPC bridge; previews in sandboxed iframes with no Node; user tools run only on explicit user action; no telemetry by default. |
| NFR-05 Accessibility | Keyboard-reachable everything; screen-reader mode (Monaco accessibility support); high-contrast theme; WCAG 2.1 AA contrast for UI chrome. |
| NFR-06 Packaging | Deliverables per release: **Windows** — NSIS `.exe` installer (per-user, optional per-machine), `.msi` for enterprise deployment, portable `.zip`; **macOS** — `.dmg` and `.zip` for Intel (x64) and Apple Silicon (arm64); Linux AppImage (best effort). Built by electron-builder; CI (GitHub Actions) builds each OS on its native runner. Code signing (Authenticode, Apple Developer ID + notarization) is configured through CI secrets; unsigned builds are allowed for internal testing and documented (SmartScreen / Gatekeeper warnings). |
| NFR-07 Maintainability | Modules < 600 lines; ESLint; unit tests for all pure logic (text tools, encoding, sort, macro engine, UDL compiler, argument macros, output parser) with ≥ 80 % line coverage of `src/core`. |
| NFR-08 Licensing | Dependency license allow-list enforced (IP-02). |
| NFR-09 Offline | Fully functional offline; no network calls unless the user invokes a network feature. |
| NFR-10 Updatability | Settings files are versioned with migration on load. |

## 7. Architecture overview

```
┌──────────────────────────── Main process (Node) ─────────────────────────┐
│ app lifecycle · single-instance · menus · window state                   │
│ services: FileService (atomic save, watch) · EncodingService (iconv-lite)│
│           SearchService (worker thread, streaming) · ToolService (spawn) │
│           TerminalService · HotExitService · SettingsStore · LargeFile   │
└───────────────▲──────────────────────────────────────────────────────────┘
                │ typed IPC (invoke/handle + event channels), allow-listed
┌───────────────┴──────── preload.js (contextBridge: window.textmason) ─────────┐
└───────────────▲──────────────────────────────────────────────────────────┘
┌───────────────┴──────────── Renderer (sandboxed, no Node) ───────────────┐
│ Workbench shell: activity bar · side bar (Explorer, Search, Outline,     │
│ Clips, Macros) · editor groups (Monaco) · panel (Results, Output,        │
│ Terminal, Preview) · status bar · command palette                        │
│ CommandRegistry ── every action is a command (menus, keys, palette,      │
│ macros all dispatch through it)                                          │
│ DocumentManager (one Monaco model per document; views share the model)  │
│ core/ pure modules: textTools, sort, columnEditor, macro, udl, argMacros,│
│        outputParser, outline rules, clips                                │
└──────────────────────────────────────────────────────────────────────────┘
```

Key decisions:

1. **Editor engine: Monaco** (MIT) — mature, accessible, multi-cursor, column select, folding, minimap, diff editor, 80+ languages, Monarch tokenizer usable for UDLs.
2. **No UI framework** in P1 (vanilla ES modules) to minimise dependencies and startup cost.
3. **Command-centric**: one `CommandRegistry`; menus, keybindings, palette and macro playback are just command dispatchers. This makes macros reliable and keybindings remappable.
4. **Pure core**: all text logic in `src/core` is DOM-free and unit-tested in Node.
5. **Search in a worker thread** in main process, streaming batched results over IPC.
6. **Large File Viewer** reads byte ranges from main process with a line-offset index built incrementally.

## 8. Data and configuration files (user data dir)

| File | Content |
|---|---|
| `settings.json` | User settings (versioned) |
| `keybindings.json` | Overrides |
| `session.json` | Open documents, layout, carets |
| `hotexit/*.json` | Unsaved buffer journal |
| `clips.json` | Clip library |
| `macros.json` | Saved macros |
| `tools.json` | User tools |
| `languages/*.json` | User Defined Languages |
| `snippets/*.json` | User snippets |
| `templates/*` | New-document templates |

## 9. Out of scope for this delivery (explicit)

Debugger, extension marketplace, remote development (SSH/containers), AI agents, Git UI, FTP/SFTP, spell check, LSP client, hex editing, settings sync — all recorded above as P2/P3 with architecture hooks.

## 10. Traceability

Each P1 requirement maps to a module and a test in `docs/TRACEABILITY.md` (produced at build).

## 11. Open questions (for review)

1. Is 50 MB the right switch-over to the Large File Viewer?
2. Is a basic (non-PTY) terminal acceptable for P1?
3. Product name "TextMason" needs a trademark clearance search.

## 12. v1.0 changes from BA and Tech Architect review

Full reviews: `docs/reviews/BA_REVIEW.md` (27 findings) and `docs/reviews/TECH_ARCH_REVIEW.md` (28 findings). Accepted items are written below as requirements; they override earlier text where they conflict.

### 12.1 New and changed requirements

| ID | Requirement | Origin | Pri | Ph |
|---|---|---|---|---|
| FR-E06 | **Byte fidelity check** on open: if `encode(decode(bytes)) ≠ bytes` show a banner, open read-only, and offer Reopen with Encoding or Hex View. Line-ending type (CRLF/LF/CR/mixed) is stored on the document outside the editor; CR-only files are written back as CR. Mixed EOL files warn before the first edit. | TA-6 | M | P1 |
| FR-E07 | **Unrepresentable characters on save**: if the text cannot be encoded in the document's encoding, block the save and offer: save as UTF-8, save with replacement `?`, or cancel. | BA | M | P1 |
| FR-F16 | **Binary detection**: NUL byte in the first 8 KB (and no UTF-16 BOM / UTF-16 pattern) ⇒ binary: open in Hex View, skipped by Find in Files. | TA-7 | M | P1 |
| FR-F17 | **Paths**: documents keyed case-insensitively on Windows; UNC and long paths supported; `textmason file:line:col` parsed relative to the caller's working directory. | TA-25 | M | P1 |
| FR-F18 | **Tail / follow mode** for log files: auto-reload and scroll to end when the file grows. | BA (NPP, TP) | S | P1 |
| FR-F19 | Save as administrator (elevated save) on Windows. | BA (NPP) | S | P2 |
| FR-F20 | Local file history (snapshots on every save, browse and compare). | BA (VSC) | S | P2 |
| FR-F21 | Pinned tabs; tab wrapping. | BA (VSC, NPP) | C | P2 |
| FR-ED20 | **Default keymap** documented in `docs/KEYMAP.md`, following common modern-editor conventions; Ctrl+D = add next occurrence; Ctrl+Shift+D = duplicate line; Shift+Alt+Up/Down offered as an alternative to Ctrl+Alt+Up/Down (which collides with Windows display-rotation hotkeys on some drivers). | BA | M | P1 |
| FR-ED21 | **Block Select Mode rules**: while on, mouse drag makes a rectangle (drag-and-drop of text is disabled), word wrap is turned off, and the rectangle is limited to existing characters (no virtual space in P1); status bar shows "BLOCK". | BA, TA-17 | M | P1 |
| FR-ED22 | Toggle line numbers; sticky scroll; clickable URLs/e-mail (Ctrl+Click opens externally). | BA | M | P1 |
| FR-ED23 | Visible end-of-line markers (¶ / CRLF glyphs) drawn as decorations on the visible range. | TA-19 | S | P1 |
| FR-V12 | Document statistics: characters, words, lines, selection counts; shown on demand and in status bar for selection. | BA (NPP, EP) | S | P1 |
| FR-V13 | Changed-lines gutter (modified since last save). | BA (VSC, NPP) | S | P2 |
| FR-V14 | Problems panel aggregating diagnostics. | BA (VSC) | S | P2 |
| FR-T11 | Copy as HTML / RTF with syntax colours. | BA (NPP plugin) | C | P2 |
| FR-T12 | HTML toolbar: insert tag, colour picker, character picker, table generator. | BA (EP) | C | P2 |
| FR-S09 | **Replace in Files** writes closed files through the same safe-save path, preserving each file's encoding, BOM and EOL, and keeps the originals in the backup folder for one-click revert. | BA, TA-27 | M | P1 |
| FR-S10 | Reload after external change is an undoable edit (does not wipe undo history). | TA-27 | S | P1 |
| FR-L07a | (split of FR-L07) Java **types**: Ctrl+underline on hover, Ctrl+Click/F12 to class, interface, enum, record, annotation, incl. nested, fully-qualified and generic references (`List<Order>` → Order). JDK / library types outside the workspace show "Declared outside workspace" instead of guessing. | BA, TA-14/15 | M | P1 |
| FR-L07b | Java **members & locals**: methods, fields, enum constants, constructors in current file; `Type.member`, `this.member`, `variable.member` via declared type; local variables/parameters; peek on Ctrl+hover. Index is cached and re-indexes unsaved open buffers after 300 ms. | BA, TA-14/15 | S | P1 |
| FR-L09 | Mobile-development languages highlighted out of the box: Swift, Kotlin, Objective-C, Dart, Java, Android XML layouts, Gradle (Groovy/Kotlin DSL), Info.plist, JSON, YAML. | User request | M | P1 |
| FR-X11 | Auto-update channel (opt-in, signed builds only). | BA | S | P2 |
| FR-K10 | Installer registers file associations and "Open with TextMason" (Windows Explorer / macOS "Open With"). | BA | S | P1 |
| FR-F14a | Print renders the whole document with syntax colours (not only the visible screen). | TA-22 | C | P1 |

### 12.2 Mobile applications (user request)

Electron does not run on iOS or Android, so mobile is delivered as a **separate shell around the same editor UI**:

| ID | Requirement | Pri | Ph |
|---|---|---|---|
| MOB-01 | **Platform-neutral renderer**: all OS access goes through the single `window.textmason` bridge API (`src/shared/api.md`); no renderer code may assume Node or Electron. Desktop implements the bridge in preload; mobile implements it with Capacitor (MIT) plugins. | M | P1 (architecture) |
| MOB-02 | **TextMason Mobile** for Android (phone + tablet) and iPadOS/iOS, built with Capacitor; packaged as `.apk`/`.aab` and `.ipa`. iOS builds require macOS + Xcode and an Apple Developer account. | S | P2 |
| MOB-03 | Mobile scope: open/edit/save files from device storage and cloud document providers (Files app / Storage Access Framework), tabs, syntax highlighting, find/replace with regex, text tools, clips, macros playback, Java Ctrl+Click equivalent as long-press → Go to Definition. | S | P2 |
| MOB-04 | Touch UX: a shortcut bar above the soft keyboard (Tab, brackets, arrows, undo/redo), pinch-zoom, long-press context menu, hardware-keyboard shortcuts on tablets; layout reflows to a single editor group under 700 px width. | S | P2 |
| MOB-05 | Not on mobile: terminal, user tools/external processes, Find in Files over arbitrary folders (limited to app-granted folders), Large File Viewer above 100 MB. | — | — |
| MOB-06 | Remote companion mode: edit files on a desktop running TextMason from a phone over the LAN (paired with a one-time code, TLS). | C | P3 |

### 12.3 Architecture adjustments (accepted)

1. Renderer served from privileged scheme `textmason://app/` (never `file://`), CSP: `default-src 'none'; script-src 'self'; worker-src 'self' blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: blob:; connect-src 'self'; frame-src textmason-preview:`. No `unsafe-eval`. *(Verified in a spike: Monaco 0.58 still ships the AMD loader and its workers run under the custom scheme.)*
2. **Utility process "indexer"** (Electron `utilityProcess`) runs Find in Files (pure JS walker with `.gitignore` support), the Java index and Large-File line indexing; streams batches to main. Ripgrep integration is P2 (per-platform binaries complicate packaging).
3. **IPC hardening**: sender-origin check on every handler, argument validation, `setWindowOpenHandler` deny, `will-navigate` blocked, permission requests denied, Electron Fuses (RunAsNode off, NODE_OPTIONS off, cookie encryption on, onlyLoadAppFromAsar on).
4. **Preview** served from a separate `textmason-preview://` origin that exposes only the previewed document's folder, inside a sandboxed iframe; Markdown rendered by an in-house minimal renderer in P1 (no HTML passthrough).
5. **Hot-exit journal** per document (§FR-F06) with snapshot written temp+rename in the private data folder; instance lock file.
6. File watching: non-recursive watchers on open files' folders + workspace tree watcher with excludes and debounce; re-stat open files on window focus; ignore echoes of our own saves.
7. Find panel is TextMason's own (extended escapes, history, Find All, Mark) built on `model.findMatches`; Monaco's replace handles `\U \L` case changes.

### 12.4 Changed NFRs

| ID | Change |
|---|---|
| NFR-01 | Targets are p95 from an automated benchmark (`npm run bench`); window shown on `ready-to-show`; only the active tab is restored eagerly. |
| NFR-02 | Idle memory ≤ 400 MB, measured as the sum of private working sets from `app.getAppMetrics()`, language workers excluded. |
| NFR-11 | Logging to a local rotating log; crash dumps kept locally (`crashReporter` with upload off). |
| NFR-12 | E2E tests with Playwright's Electron support (P2; P1 has a scripted launch smoke test that fails on any CSP violation or console error). |

### 12.5 Declined or deferred review items (with reason)

| Item | Decision |
|---|---|
| Move Emmet to P1 (BA) | Deferred to P2: needs a bundled engine; clip library + snippets cover the common cases in P1. |
| Move Format Document to P1 (BA) | Partially accepted: Monaco's built-in formatters for JSON/JS/TS/CSS/HTML are exposed in P1; other languages wait for LSP (P2). |
| Real PTY terminal in P1 (BA) | Declined for P1: native module complicates Windows/macOS packaging; Basic terminal + external terminal accepted by Tech Architect. |
| MessagePort chunk streaming for every file (TA-5) | Accepted in simplified form: chunked transfer (≤ 4 MB per message) via invoke; documents above 32 MB go to the Large File Viewer. |
| Ripgrep (TA-10) | Deferred to P2 (see 12.3.2). |
| Separate personas for migrating users and screen-reader users (BA) | Accepted into §4 below. |

### 12.6 Additional personas and journeys

| Persona | Need |
|---|---|
| **Java developer** | Ctrl+Click through classes without starting a heavyweight IDE |
| **Migrating user** | Familiar shortcuts and concepts from their previous editor |
| **Screen-reader user** | Full keyboard operation, accessible editor mode |
| **Mobile developer** | Swift/Kotlin/Dart/XML editing on desktop, quick edits on tablet (P2) |

Journeys (each is also an acceptance test): J1 open a 2 GB log, search `ERROR`, jump to hit. J2 bookmark matching lines, delete them, save as Windows-1252, reopen byte-identical. J3 record a macro and run it to end of file. J4 configure a user tool `python $(FilePath)`, run it, click an error line in Output. J5 open a Maven project folder, Ctrl+Click from a controller to a service class to a repository method, Alt+Left back twice.


## 13. Change log

| Version | Date | Change |
|---|---|---|
| 0.9 | 2026-12-09 | Draft for review (working name "Kiln Studio") |
| 1.0 | 2026-12-09 | Baselined after BA and Tech Architect reviews; Java Ctrl+Click, installers and mobile requirements added |
| 1.1 | 2026-12-09 | Product renamed to **editSlate** (app name, identifiers, installers, icon). IP-04 still applies: a trademark clearance search for "TextMason" is required before public release. |
| 1.2 | 2026-12-10 | Requirements list v2 added (docs/REQUIREMENTS_GAP_v2.md): compare options, table view, folder and binary compare, export report; two-way and three-way merge with conflict markers; Git integration; JSON/XML/SQL/timestamp/UUID utilities; breadcrumbs; replace preview; hidden-files option. Release gate (`npm run verify`) is mandatory before packaging. |
| 1.3 | 2026-12-10 | Product renamed from editSlate to **TextMason**, tagline "Shape Your Text. Your Way." (app name, identifiers, protocols, environment variables, installers). FR-TP-002/003/015/017/018/019 completed. IP-04 applies: a trademark clearance search for "TextMason" is required before public release. |
