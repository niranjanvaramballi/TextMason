# Traceability — SPEC v1.0 P1 requirements → implementation → verification

> Written for version 0.1.0, which was built on Electron. Requirements and test IDs still apply; the code is now Rust: the app in `native/`, the services in `crates/`. Mentions of Monaco, `src/` and npm describe the old app. Today's acceptance tests are in [native/UAT-MAP.md](native/UAT-MAP.md).

Legend: **Done** = implemented and verified · **Done\*** = implemented, verified by code review/manual path only (no automated check) · **Partial** = implemented with a stated gap · **Deferred** = moved to P2 with reason.
Tests: `U:` unit test in `test/*.test.mjs` · `E:` end-to-end check in `test/e2e/smoke.js` (31 checks, run against both the dev build and the packaged asar build) · `R:` restart test `test/e2e/restore.js`.

## Files, sessions, encodings

| Req | Status | Implementation | Verification |
|---|---|---|---|
| FR-F01 tabs (dirty, close, hover path, drag reorder) | Done | `renderer/workbench.mjs` renderTabs | E: split/clone, screenshot |
| FR-F02 new/open/save/save as/save all/close/close others/reopen closed | Done | `app.mjs` file.* commands | E: UTF-16 save round-trip |
| FR-F03 recent files/folders, failed entries moved to end | Done | `app.mjs` updateRecent, recent:failed | Done\* |
| FR-F04 folder workspace explorer (create/rename/delete-to-trash/reveal/copy path) | Done | `features/sidebar.mjs` | E: open folder |
| FR-F05 session restore | Done | `app.mjs` saveSession/restoreSession | E: session saved · R: 14 docs restored |
| FR-F06 hot exit journal (1 s debounce), conflict banner on restore | Done | `workbench.mjs` journal, `main/stores.mjs` HotExit | E: journal written · R: unsaved text recovered after abrupt exit |
| FR-F07 external change detection, undoable reload | Done | `main/fileService.mjs` FileWatcher, `app.mjs` onDiskChange | Done\* |
| FR-F08 drag & drop files/folders | Done | `app.mjs` installDragDrop (webUtils.getPathForFile) | Done\* |
| FR-F09 command line `file:line:col`, single instance, `--new-window` | Done | `main/main.mjs` argvFiles, second-instance | Done\* |
| FR-F10 document templates | Done | `fs:templates`, file.newFromTemplate | Done\* |
| FR-F14/F14a print whole document with colours | Done\* | `app.mjs` file.print → `win:print` | manual path |
| FR-F15 read-only toggle, file properties | Done | file.toggleReadOnly, file.properties | Done\* |
| FR-F16 binary detection → hex | Done | `core/encoding.mjs` isBinary | U · E |
| FR-F17 paths (case-insensitive identity, UNC via Uri.file) | Partial | `samePath`, `norm` | long-path cwd warning not implemented |
| FR-F18 follow/tail mode | Done | view.tail + onDiskChange | Done\* |
| FR-E01 detection (BOM, UTF-8 validity, UTF-16 heuristic, fallback) | Done | `core/encoding.mjs` | U · E |
| FR-E02 reopen/save with encoding (28 encodings) | Done | file.reopenWithEncoding / saveWithEncoding | E: status bar shows encoding |
| FR-E03 EOL detect/convert incl. CR-only | Done | `core/textTools.mjs`, file.changeEol, main write normalises | U · E |
| FR-E05 .editorconfig | Done | `core/editorconfig.mjs`, `features/editorconfig.mjs` | U |
| FR-E06 byte-fidelity check → read-only banner | Done | decode().lossless, showDocBanners | U |
| FR-E07 unrepresentable characters on save | Done | `unrepresentable()`, saveDoc dialog | U · E |
| FR-B01 full editor ≤ 32 MB, heavy features off > 10 MB, ≤ 4 MB IPC chunks | Done | `fileService.read`, `writeText` chunking | Done\* |
| FR-B02 Large File Viewer (sparse checkpoints, background index, search) | Done | `indexer/indexer.mjs`, `features/customEditors.mjs` | E: 40 MB log first page < 3 s, line 250 000 reached |

## Editing, text tools, search

| Req | Status | Implementation | Verification |
|---|---|---|---|
| FR-ED01 undo/redo, undo restores selection, undo to last save | Done | Monaco + edit.undoToSave | E: single-step undo |
| FR-ED02 multi-cursor | Done | Monaco + keymap | — |
| FR-ED03/ED21 Block Select Mode toggle with rules | Done | edit.toggleBlockSelect (`columnSelection`, wrap off, DnD off) | E |
| FR-ED04 column editor (text / numbers, radix, padding) | Done | `features/textCommands.mjs` columnEditor | U · E |
| FR-ED05 indent/outdent, tabs vs spaces | Done | Monaco | — |
| FR-ED06 duplicate/move/join/split/insert/transpose lines | Done | edit.duplicate, text.join*, Monaco actions | Done\* |
| FR-ED07 comment toggle | Done | Monaco | — |
| FR-ED08 brackets, auto-close, matching-tag rename | Done | Monaco (`linkedEditing`) | — |
| FR-ED09 folding (syntax/indent), fold all | Done | Monaco + UDL folding provider | U (UDL folding) |
| FR-ED10 wrap, whitespace, indent guides, up to 20 rulers | Done | settings + view.* | — |
| FR-ED11 zoom | Done | view.zoom* | — |
| FR-ED12 completion: words, keywords, snippets | Done | Monaco + `features/languages.mjs` loadSnippets | — |
| FR-ED14 go to line, bracket, last edit, back/forward | Done | nav.* | E: Alt+Left twice |
| FR-ED15 bookmarks incl. copy/cut/delete marked & unmarked, inverse | Done | `features/bookmarks.mjs` | E |
| FR-ED16 insert date/time, file, special character | Done | edit.insert* | Done\* |
| FR-ED17 overtype | Done | `features/keyboard.mjs` (Monaco exposes no toggle; TextMason implements it) | Done\* |
| FR-ED19 drag text | Done | Monaco | — |
| FR-ED20 documented default keymap, no conflicts | Done | `commands.mjs`, `docs/KEYMAP.md` | conflict check script (0 conflicts, 0 chord clashes) |
| FR-ED22 line-number toggle, sticky scroll, clickable URLs | Done | settings/view.lineNumbers | — |
| FR-ED23 visible EOL markers | Done | `bookmarks.mjs` installEolMarkers | Done\* |
| FR-T01..T07 case, sort (3 keys, numeric, unique), dedupe, blank lines, trim, reverse, shuffle, tabs/spaces, Base64/URL/HTML/JSON, JSON/XML format, align | Done | `core/textTools.mjs`, `features/textCommands.mjs` | U (100 k-line sort < 2 s) · E |
| FR-T08 MD5/SHA-1/SHA-256 | Done | `core/md5.mjs`, WebCrypto | U (RFC vectors) |
| FR-S01 find/replace: case, word, regex, multiline, in-selection, extended escapes, `$1`/`\1`, `\U \L \E` | Done | `features/search.mjs` | U (escapes) |
| FR-S02 Find All in document → results | Done | search scope "Current document" | Done\* |
| FR-S03 Find in Files (globs, .gitignore, binary skip, env vars, streaming, cancel) | Done | `indexer/indexer.mjs`, `indexer/globs.mjs` | U (globs) · E |
| FR-S04 results with jump to file:line:col | Done | `features/panel.mjs` | E |
| FR-S05/S09 Replace in Files with confirmation, preserves encoding/EOL, backups | Done | replaceInFolder + safe save backups | Done\* |
| FR-S06 search history | Done | `history` store + datalists | Done\* |
| FR-S10 undoable reload | Done | reloadDoc pushEditOperations | Done\* |

## Views, languages, macros, tools, compare, settings

| Req | Status | Implementation | Verification |
|---|---|---|---|
| FR-V01/V02 split (2 groups) + clone view on shared model | Done | `workbench.mjs` split/cloneToOther | E |
| FR-V03 synchronized scrolling | Done | setSyncScroll | E |
| FR-V04 minimap / document map | Done | Monaco minimap | — |
| FR-V05 function list / outline with filter | Partial | `core/outline.mjs` (22 languages); other languages fall back to Monaco's symbol picker | U |
| FR-V06 command palette + Quick Open (`:line`, `@symbol`) | Done | `features/palette.mjs` | E: 183 commands |
| FR-V07 Ctrl+Tab MRU switcher, open-editors list | Done | switchDocument, explorer "Open Editors" | Done\* |
| FR-V08 status bar | Done | `features/statusbar.mjs` | E |
| FR-V09 full screen, always on top, toggle bars | Done | view.* | — |
| FR-V12 document statistics | Done | view.stats | — |
| FR-L01/L02 ≥ 70 languages, detection by name/ext/first line | Done | Monaco (91 languages) + `features/languages.mjs` | — |
| FR-L03 User Defined Languages (JSON → Monarch + folding), live reload | Done | `core/udl.mjs` | U · E |
| FR-L06 JS/TS/JSON/CSS/HTML intelligence | Done | Monaco workers (same-origin) | spike |
| **FR-L07a Java Ctrl+Click to types** | Done | `core/javaSymbols.mjs`, `features/javaNav.mjs`, indexer | U (11 tests) · E (controller→service) |
| **FR-L07b Java members, locals, peek, cached index, unsaved buffers** | Done | resolveJavaSymbol, shadow models, `java-index-cache.json`, 300 ms buffer push | U · E (repo.save→interface, Util.log) |
| FR-L07 "Declared outside workspace" message | Partial | JDK/library types are deliberately not guessed; Monaco shows its standard "No definition found" message | U (List → no guess) |
| FR-L09 mobile languages (Swift, Kotlin, Obj-C, Dart, Java, XML, Gradle, plist) | Done | Monaco + extra mappings (Gradle uses Java/Kotlin highlighting) | — |
| FR-M01/M02 macro record/play/N times/to EOF, save, named commands, shortcuts | Done | `core/macro.mjs`, `features/keyboard.mjs` | U · E |
| FR-M03 clip library (`$SEL$`, `$CARET$`, groups, add selection) | Done | `features/sidebar.mjs` | Done\* |
| FR-M04 clipboard history (30) | Done | keyboard.mjs | Done\* |
| FR-M05 snippets | Done | loadSnippets | — |
| FR-M07 Python/PHP/awk via text-filter tools | Done | `features/tools.mjs` | E (`sort` filter) |
| FR-X01..X03 user tools, argument macros, output capture, new doc, text filter, clickable output | Done | `core/tooling.mjs`, `features/tools.mjs`, `features/panel.mjs` | U · E |
| FR-X04 Basic terminal + external terminal | Done | `main/processes.mjs`, panel | Done\* |
| FR-X05 Markdown (live) / HTML (on save) preview, separate origin | Done | `core/markdown.mjs`, `textmason-preview:` protocol | U · E |
| FR-C01/C02 compare two documents / with saved | Done | Monaco diff editor | E |
| FR-C03 hex view | Done | customEditors.mjs | E |
| FR-K01 settings JSON + settings dialog | Done | stores.mjs, settings.mjs | — |
| FR-K02 keybindings editor, conflicts, JSON | Done | palette.mjs | E |
| FR-K03/K04 themes (original Ember Dark/Light, High Contrast, follow OS), fonts | Done | settings.mjs, styles.css | screenshot |
| FR-K05 backup/restore all settings, macros, clips, languages | Done | store:export/import | Done\* |
| FR-K07 i18n framework | **Deferred** | UI strings are not yet externalised; moved to P2 together with translations | — |
| FR-K10 file associations / "Open with" | Partial | electron-builder config (CI builds); the locally built NSIS & MSI add Explorer "Open with TextMason" for all files and folders, not per-extension associations | — |

## Non-functional & IP

| Req | Status | Evidence |
|---|---|---|
| NFR-03 safe save (backup + in-place write + retry), temp+rename only for new files | Done | `fileService.write` |
| NFR-04 security: contextIsolation, sandbox, CSP, `textmason://` scheme, sender-frame validation, preload allow-list, window/navigation/permission denial, Electron Fuses | Done | `main.mjs`, `preload.cjs`, `electron-builder.yml` (fuses verified by running the packaged build) |
| NFR-06 packaging | Done | `.exe` (NSIS), `.msi`, `.zip` (Windows), `.zip` (macOS x64/arm64), AppImage built locally; CI workflow builds signed `.exe/.msi/.dmg` on native runners |
| NFR-07 ≥ 80 % line coverage of core | Done | 97.8 % lines (node --experimental-test-coverage) |
| NFR-09 offline, no telemetry | Done | no network calls; crash dumps local only |
| NFR-11 local crash dumps | Partial | crashReporter (upload off); rotating log file not yet implemented |
| NFR-12 smoke test fails on console errors | Done | `test/e2e/smoke.js` (0 console errors) |
| IP-01..IP-09 | Done | clean-room code; license check passes (7 deps, all permissive); `THIRD_PARTY_NOTICES.md`; source scan finds no reference-product names; original icon & palettes |
| MOB-01 platform-neutral renderer bridge | Done | renderer uses only `window.textmason` (preload) — no Node/Electron imports in `src/renderer` |
