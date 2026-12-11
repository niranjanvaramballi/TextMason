# TextMason — Spec Conformance Audit (SPEC v1.1, P1 scope)

Date: 2026-12-09 · Auditor: QA lead · Method: read all of `src/**` (≈4.6 k lines), greps, `node scripts/license-check.js` (pass, 7 deps), `npm test` (72 tests: 71 pass, 1 skipped).
§12 overrides earlier sections. `docs/TRACEABILITY.md` was not trusted; every row below is from the code. Nothing was checked at runtime in Electron (no display).

## Summary

| Scope | Implemented | Partial | Different | Not implemented | Not verifiable |
|---|---|---|---|---|---|
| FR-* P1 + §12.1 + MOB-01 (100 items) | 75 | 23 | 1 | 1 | 0 |
| NFR-01..12 | 5 | 5 | 0 | 0 | 2 |
| IP-01..09 | 7 | 1 | 0 | 0 | 1 |
| §12.3 architecture items (7) | 3 | 3 | 1 | 0 | 0 |

## Requirement table

| Req ID | Status | Evidence | Gap |
|---|---|---|---|
| FR-F01 | Implemented | workbench.mjs renderTabs (dirty class, close btn, `title`=path, drag/drop splice) | — |
| FR-F02 | Implemented | app.mjs file.new/open/save/saveAs/saveAll/close/closeAll/closeOthers/reopenClosed | — |
| FR-F03 | Partial | app.mjs updateRecent, `recent:failed`; openFileAt | A recent file that no longer exists opens as a new untitled doc (openFileAt `!st.exists` branch), so it is never "moved to end". Only read errors trigger `recent:failed` |
| FR-F04 | Implemented | sidebar.mjs renderExplorer/entryMenu (new, rename, trash, reveal, copy path) | — |
| FR-F05 | Implemented | app.mjs sessionSnapshot/restoreSession (view states, groups, orientation, folder) | Restores every tab fully (see NFR-01) |
| FR-F06 | Implemented | workbench.mjs journal (1000 ms debounce, untitled included); stores.mjs HotExit temp+rename; app.mjs restoreJournal shows a "Compare" banner when the disk file changed; autosave afterDelay/onFocusChange | See §12.3.5 (multi-instance) |
| FR-F07 | Implemented | main FileWatcher + app.mjs onDiskChange (auto-reload clean, banner when dirty, toast on delete) | — |
| FR-F08 | Implemented | app.mjs installDragDrop (webUtils path, folders open as workspace) | — |
| FR-F09 | Implemented | main.mjs argvFiles, requestSingleInstanceLock, second-instance, `--new-window` | — |
| FR-F10 | Implemented | main `fs:templates`, app.mjs file.newFromTemplate | — |
| FR-F14 | Partial | app.mjs file.print → main `win:print` | No print preview (OS dialog only). No footer or page numbers |
| FR-F14a | Implemented | file.print colorizes the whole model | — |
| FR-F15 | Implemented | file.toggleReadOnly, file.properties | Read-only is an editor flag, not the file attribute |
| FR-F16 | Implemented | core/encoding.mjs isBinary; fileService.read → hex Doc; engine.search skips binary | — |
| FR-F17 | Partial | util.samePath, fileService.norm, argvFiles(cwd) | Long-path (>260) handling is not implemented |
| FR-F18 | Implemented | view.tail + onDiskChange revealLine | — |
| FR-E01 | Implemented | encoding.mjs detectEncoding (BOM, UTF-16 heuristic, UTF-8 validity, fallback setting) | — |
| FR-E02 | Implemented | ENCODINGS (28), file.reopenWithEncoding/saveWithEncoding, statusbar enc | ISO-8859 only -1/-2/-5/-15 |
| FR-E03 | Implemented | textTools.detectEol, file.changeEol (CR kept in `doc.eol`), fileService.write eol | — |
| FR-E05 | Implemented | core/editorconfig.mjs + features/editorconfig.mjs, `doc:willSave` trim/final newline | eol/charset apply only to empty files |
| FR-E06 | Implemented | decode().lossless → readOnly + showDocBanners (Reopen/Hex); mixedEol banner | The mixed-EOL warning is a passive banner when the file opens, not a prompt on the first edit |
| FR-E07 | Implemented | unrepresentable(); saveDoc dialog (UTF-8 / `?` / Cancel) | — |
| FR-ED01 | Implemented | Monaco undo; edit.undoToSave | — |
| FR-ED02 | Implemented | multiCursorModifier alt, keymap Ctrl+Alt+Up/Down, Ctrl+D, Ctrl+Shift+L | — |
| FR-ED03 | Different | edit.toggleBlockSelect (`columnSelection`) | Shift+Alt+Up/Down is bound to add-cursor (allowed by §12 ED20). Shift+Alt+Left/Right does not extend a column selection |
| FR-ED04 | Implemented | textCommands.columnEditor + textTools.columnSequence (radix, pad, step) | — |
| FR-ED05 | Partial | settings editorOptions autoIndent/full, `formatOnPaste` | "Auto-indent on paste" maps to formatOnPaste, which only works for languages with a formatter (JS/TS/JSON/CSS/HTML) |
| FR-ED06 | Partial | edit.duplicate, text.join*, splitLines, insertLine*, transposeLetters | No "transpose lines" command |
| FR-ED07–ED11 | Implemented | Monaco actions + keymap; rulers ≤20; mouseWheelZoom | Ctrl+wheel zoom bypasses `state.zoom`, so the status bar does not show it |
| FR-ED12 | Partial | wordBasedSuggestions, languages.loadSnippets | No keyword completion for Monarch-only languages. No user completion lists besides snippets |
| FR-ED14 | Partial | app.mjs pushNav/goNav, nav.lastEdit, gotoLine `l:c` | Back/forward records only cross-file opens, Go to Line, results and outline clicks. Same-file F12/Ctrl+Click jumps are not recorded |
| FR-ED15 | Implemented | bookmarks.mjs (markMatching, inverse, copy/cut/delete marked/unmarked as one undo step) | — |
| FR-ED16/17 | Implemented | edit.insertDateTime/insertFile/insertChar; keyboard.mjs overtypePrepare + status INS/OVR | — |
| FR-ED19 | Implemented | Monaco dragAndDrop (not runtime-verified between groups) | — |
| FR-ED20 | Implemented | commands.mjs DEFAULT_KEYMAP; docs/KEYMAP.md | — |
| FR-ED21 | Implemented | toggleBlockSelect sets wordWrap off and dragAndDrop false; status "BLOCK" | — |
| FR-ED22/23 | Implemented | view.lineNumbers, stickyScroll, `links`; bookmarks.installEolMarkers (visible range) | — |
| FR-T01–T03 | Implemented | textTools case/sortLines (3 keys, numeric, unique)/dedupe/deleteBlank/trim/reverse/shuffle | — |
| FR-T04 | Partial | textTools.spacesToTabs({leadingOnly}) | The UI exposes only "Leading Spaces to Tabs". The "all" mode exists in core but has no command |
| FR-T05–T08 | Implemented | textTools encoders, jsonPretty/xmlPretty, alignOn, md5 + WebCrypto | — |
| FR-S01 | Partial | search.mjs buildRegex/docMatches/replaceAllInDoc; textTools.unescapeExtended/expandReplacement; Monaco find widget | Extended mode and `\U\L\E` exist only in the side-bar panel, which has no Find Next or Replace-one (only Find All/Replace All/Count/Mark). The Monaco widget has wrap-around but no extended mode. The `u` flag is always forced, which rejects some valid non-Unicode patterns. In-selection works only for one selection in document scope |
| FR-S02 | Implemented | Monaco widget (highlights, count); findAllInDocs | — |
| FR-S03 | Implemented | indexer engine.search/walk (globs, .gitignore, binary skip, expandEnv, batches, cancel) | — |
| FR-S04 | Partial | panel.addResultFile/openAt | No "results-only view (matching text only)" |
| FR-S05 | Partial | search.replaceInFolder (confirm dialog; open docs get undoable edits) | No preview of the replacement text, only the hit list plus a count prompt |
| FR-S06 | Partial | `history` store + datalists, remember() (25 entries) | The list cannot be managed (no delete/clear UI) |
| FR-S09 | Partial | replaceInFolder → fs:write with original encoding/EOL; fileService backups | Backups are pruned to the last 3 per file. No one-click revert. Lossy-decoded files are skipped |
| FR-S10 | Implemented | workbench.reloadDoc pushEditOperations | — |
| FR-V01–V04 | Implemented | workbench split/moveTab/cloneToOther/setSyncScroll; minimap | 2 groups max (P1 ok) |
| FR-V05 | Implemented | core/outline.mjs (19 rule sets) + filter; falls back to Monaco quickOutline | — |
| FR-V06–V08 | Implemented | palette.mjs (shortcuts shown, fuzzy), switchDocument MRU, Open Editors, statusbar.mjs | — |
| FR-V09 | Partial | view.fullscreen/alwaysOnTop/toggleSidebar/Panel/StatusBar | No distraction-free mode. No toolbar exists to toggle |
| FR-V12 | Implemented | view.stats; status bar selection chars/lines | Words are not shown in the status bar |
| FR-L01–L03 | Implemented | Monaco languages; languages.detectLanguage (ext, filename, first line, UDL firstLine); core/udl.mjs + live reload | — |
| FR-L06 | Implemented | Monaco workers (same origin) | — |
| FR-L07a | Partial | javaSymbols.resolveType/resolveJavaSymbol; javaNav definition provider + shadow models | The "Declared outside workspace" message is not shown (empty result → Monaco "No definition found"). JDK names that are not explicitly imported (java.lang, `java.util.*`) fall through to "any workspace match" and can guess wrong |
| FR-L07b | Partial | members/locals/`this.`/`var` inference; 300 ms java.update; java-index-cache.json | The index does not see on-disk changes to files that are not open (no workspace watcher). Same-file jumps are not in Alt+Left history |
| FR-L09 | Implemented | Monaco + EXTRA_EXT (.gradle→java, .kts, .plist→xml) | — |
| FR-M01/M02 | Implemented | core/macro.mjs, keyboard.mjs (times/untilEnd, save, `macro.run.<slug>` bindable, viewSteps/edit JSON) | Mouse actions are not recorded |
| FR-M03 | Partial | sidebar.installClips/insertClip ($SEL$, $CARET$, groups, dbl-click) | No import/export of a clip JSON file (only in-app JSON editing and the global backup) |
| FR-M04 | Implemented | keyboard.mjs clipHistory (30), edit.pasteFromHistory | Not persisted |
| FR-M05/M07 | Implemented | loadSnippets; tools filter action / tools.filterAdhoc | — |
| FR-X01–X03 | Implemented | core/tooling.expandArgs (all 9 macros), tools.mjs runTool (output/newdoc/filter/none, saveFirst), panel output + `tools.outputPattern` | Per-tool shortcut is positional only (Ctrl+1..4, tools.run1..9) |
| FR-X04 | Partial | main/processes.mjs TerminalService, openExternalTerminal; panel newTerminal ("Basic" badge) | Colours are stripped (`stripAnsi`, TERM=dumb, FORCE_COLOR=0), but the spec says colour passthrough. Shell choice is only via settings; there is no shell picker |
| FR-X05 | Partial | customEditors.mountPreview, markdown.mjs, `textmason-preview:` protocol | HTML preview refreshes on save only. **"Open in browser" never works**: it sends `file://` to `shell:openExternal`, which main rejects (http/https/mailto only) |
| FR-C01–C03 | Implemented | mountDiff (inline, next/prev, ignore ws), compareWithSaved, mountHex (offset, go to offset, toggle) | — |
| FR-K01 | Implemented | stores.mjs settings JSON, settings.settingsDialog, live `settings` event | — |
| FR-K02 | Partial | palette workbench.keybindings, captureKey, keybindings.json | No reset to default. conflicts() checks only the default keymap; a user clash is silently replaced, with only a toast |
| FR-K03 | Partial | settings.defineThemes (dark/light/HC), `auto` follows OS | No user theme JSON |
| FR-K04/K05 | Implemented | editorOptions font/ligatures/cursor/lineHeight; store:export/import | — |
| FR-K07 | Not implemented | UI strings are hard-coded throughout | P1 requires the framework; TRACEABILITY marks it "Deferred" without a spec change |
| FR-K10 | Implemented | electron-builder.yml fileAssociations, build/nsis/installer.nsi, build/msi/product.wxs | Never run on Windows/macOS |
| FR-B01 | Implemented | fileService.read threshold/CHUNK 4 MB, writeBegin/Chunk; workbench heavyOff >10 MB | — |
| FR-B02 | Partial | indexer engine largeOpen/largeLines/largeSearch; customEditors.mountLarge | Search hits arrive only at `done`, not streamed (AC). Plain text, case-insensitive only. UTF-16 large files split on 0x0A bytes |
| MOB-01 | Partial | preload.cjs `window.textmason`; no Node/Electron imports in src/renderer | `src/shared/api.md` (the required bridge contract) does not exist |
| NFR-01 | Partial | createWindow `ready-to-show` | restoreSession reads every tab eagerly, but §12.4 says active tab only. No `npm run bench` script |
| NFR-02 | Not verifiable | — | No measurement tooling |
| NFR-03 | Implemented | fileService.write: backup copy, r+ write/truncate/fsync, 4 attempts with backoff (EBUSY/EPERM/EACCES), temp+rename only for new files; saveDoc read-only prompt; journal ≤1 s | Backup is best-effort and keeps 3 versions |
| NFR-04 | Partial | webPreferences contextIsolation/sandbox/nodeIntegration false; CSP no unsafe-eval; preload INVOKE/EVENTS allow-lists; sandboxed iframes; no telemetry | **Test hooks stay live in packaged builds**: `TEXTMASON_UAT` imports any module into the main process, `TEXTMASON_SMOKE` runs any JS in the renderer, `TEXTMASON_COVERAGE` attaches the debugger. These undo the RunAsNode/NODE_OPTIONS fuse hardening. Argument validation is minimal (`tool:run`, `term:create`, `store:set` values unchecked) |
| NFR-05 | Not verifiable | accessibilitySupport setting, HC theme, aria labels | No screen-reader or contrast check |
| NFR-06 | Implemented | electron-builder.yml (NSIS x64/arm64, MSI x64, zip x64, dmg/zip x64+arm64, AppImage); release.yml | No ARM64 portable zip. Not executed on Windows/macOS |
| NFR-07 | Partial | All modules <600 lines (max 399); tests pass | No ESLint config or script |
| NFR-08/09 | Implemented | license-check in CI; crashReporter upload off | The HTML preview CSP allows `img-src *` (remote images) |
| NFR-10 | Implemented | stores.migrateSettings (`$version`, no-op) | — |
| NFR-11 | Partial | crashReporter local | No rotating log |
| NFR-12 | Partial | test/e2e/smoke.js collects `console.error` | CSP violations are not captured (no `securitypolicyviolation` listener). The run records errors rather than failing on them |
| IP-01 | Not verifiable | No copied headers found | Process requirement |
| IP-02 | Implemented | `node scripts/license-check.js` → 7 prod deps OK (dompurify passes via Apache-2.0 alternative); CI step present | The check skips duplicate package names at other versions |
| IP-03/IP-09 | Implemented | THIRD_PARTY_NOTICES.md (Monaco, codicon, Electron/FFmpeg), gen-notices in CI | — |
| IP-04 | Implemented | grep of src/, README, USER_GUIDE, KEYMAP: no reference product names | The default font list names "JetBrains Mono"/"Cascadia Code" (font family names, nominative) |
| IP-05 | Partial | menu.mjs:52, app.mjs:371, USER_GUIDE:64 | The "Define Your Language…" label copies a reference product's distinctive menu text; rename it (e.g. "User Defined Languages…") |
| IP-06–08 | Implemented | util.icon inline SVG; original palettes; SAMPLE_UDL in-house; remappable keymap | — |
| §12.3.1 | Implemented | main.mjs CSP + index.html meta; `textmason://app` scheme | Adds `textmason-preview:` to img/child/base-uri (consistent) |
| §12.3.2 | Implemented | utilityProcess indexer (search, Java index, large file) | — |
| §12.3.3 | Partial | handle() sender-frame check, windowOpen deny, will-navigate, permissions deny, fuses | Argument validation is partial. See the NFR-04 test-hook finding |
| §12.3.4 | Implemented | `textmason-preview://<token>` per folder, sandboxed iframe, in-house Markdown with HTML escaped | — |
| §12.3.5 | Partial | HotExit temp+rename | No instance lock file. With `--new-window`, two instances share `HotExit/`, and `hotexit:clearExcept` on one window's close deletes the other window's journals (data-loss risk) |
| §12.3.6 | Partial | FileWatcher (open files' folders, 150 ms debounce, own-write echo), focus re-stat | No workspace tree watcher (Explorer and Java index miss external changes) |
| §12.3.7 | Different | search.mjs own panel uses `RegExp.exec` on getValue(), not `model.findMatches` | History, Find All and Mark exist. See FR-S01 |

## Doc claims not supported by code

| Doc | Claim | Reality |
|---|---|---|
| TRACEABILITY | FR-F03 "failed entries moved to end" Done | Missing files open as untitled docs; never reordered |
| TRACEABILITY | FR-S01 Done (extended, in-selection, `\U\L\E`) | Only via the Find All/Replace All panel; no find-next in extended mode |
| TRACEABILITY | FR-S05/S09 Done ("backups", "one-click revert" implied) | No revert UI; only 3 backups kept; no replace preview |
| TRACEABILITY | FR-S06 Done | History cannot be managed |
| TRACEABILITY | FR-S04 Done | Results-only view missing |
| TRACEABILITY | FR-X04 Done | Colour passthrough missing (ANSI stripped); no shell picker |
| TRACEABILITY | FR-X05 Done | External-browser button always fails; HTML not live |
| TRACEABILITY | FR-K02 / FR-K03 Done | No keybinding reset; no user theme JSON |
| TRACEABILITY | FR-M03 Done | No clip import/export |
| TRACEABILITY | FR-B02 Done ("search") | Large-file search is not streamed |
| TRACEABILITY | FR-ED06, FR-ED12, FR-V09 Done | Transpose lines, keyword/user completion lists, distraction-free mode/toolbar missing |
| TRACEABILITY | FR-L07b Done "index updates" | Only buffers edited in-app; no workspace watcher |
| TRACEABILITY / TEST_REPORT J5 | Alt+Left back navigation | Works for cross-file jumps only; same-file definition jumps are not recorded |
| TRACEABILITY | FR-K07 "Deferred" | The spec still says P1 (framework); there is no approved change |
| TRACEABILITY | FR-K10 Partial "not per-extension associations" | Understates: electron-builder.yml declares per-extension fileAssociations (unverified on Windows) |
| TRACEABILITY | MOB-01 Done | `src/shared/api.md` is missing |
| TRACEABILITY | NFR-04 Done | Env-var test hooks allow code execution in packaged builds |
| TRACEABILITY | NFR-07 "97.8 % lines" | TEST_REPORT says 99.87 %. ESLint is absent |
| TRACEABILITY | NFR-12 "fails on console errors" | Smoke test records console.error only; CSP violations not captured, no hard fail |
| TRACEABILITY | IP-01..09 Done ("no reference-product names") | Names absent, but the "Define Your Language" label mirrors reference UI text |
| TRACEABILITY / TEST_REPORT | Smoke check count | 31 checks (TRACEABILITY) vs 32 (TEST_REPORT); header cites SPEC v1.0, current is v1.1 |
| TEST_REPORT | Unit 42 + integration 30 | Matches `npm test` (72 tests: 71 pass, 1 skipped) — confirmed |
