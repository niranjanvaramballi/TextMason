# TextMason 0.1.0 — Test Report

> Written for version 0.1.0, which was built on Electron. Requirements and test IDs still apply; the code is now Rust: the app in `native/`, the services in `crates/`. Mentions of Monaco, `src/` and npm describe the old app. Today's acceptance tests are in [native/UAT-MAP.md](native/UAT-MAP.md).

| | |
|---|---|
| Date | 2026-12-09 |
| Build under test | TextMason 0.1.0 (dev build and packaged build; Windows/macOS/Linux packages carry the identical `app.asar`, SHA-256 `e148d22a…`) |
| Result | **All suites green. 15 bugs found and fixed. 1 residual third-party log message (no user impact).** |

## 1. Summary

| Suite | What it covers | Tests | Result |
|---|---|---|---|
| Unit (JUnit XML: `reports/junit.xml`) | Pure logic: text tools, encodings, Java symbols, UDL, macros, outline, markdown, editorconfig, globs, tooling, MD5 | 42 | 42 pass |
| Integration | Main-process services against real files and processes: safe save, retries, backups, watcher, stores, hot exit, user tools, terminal, indexer engine (Find in Files, Java index, Large File Viewer) | 30 | 29 pass, 1 skipped (read-only check needs a non-root user; an equivalent mode-bit test runs instead) |
| Smoke (end-to-end, in Electron) | 32 scripted checks of the main features | 32 | 32 pass, 0 console errors (dev and packaged) |
| Restart / recovery | Session and unsaved-buffer recovery after an abrupt exit | 5 | 5 pass (packaged) |
| UAT (real keyboard and mouse input) | Spec journeys J1–J5, 35 user flows, and a command sweep (every one of ~190 commands × 5 editor states) | 41 (+ 32 smoke in the same run) | 73/73 pass (dev and packaged) |
| Regression | Full re-run of every suite after each fix, plus 14 targeted regression tests (`BUG-xxx` / `REG-015` in test names) | all | pass |

Commands: `npm test`, `npm run test:junit`, `npm run test:coverage` (fails the build below 95 %), smoke/restore/UAT via `TEXTMASON_SMOKE` / `TEXTMASON_UAT` (see `README.md`).

## 2. Code coverage

### Unit + integration (Node, `npm run test:coverage`, hard gate 95 %)
| Layer | Lines | Branches | Functions |
|---|---|---|---|
| `src/core` (11 modules) | 99.8 % | 96.5 % | 97.4 % |
| `src/indexer` (engine, globs) | 100 % | 93.2 % | 94.3 % |
| `src/main` services (fileService, stores, processes) | 100 % | 92.2 % | 92.6 % |
| **All measured files** | **99.87 %** | **95.19 %** | **95.82 %** |

LCOV: `reports/lcov.info`. Per-file table: `reports/coverage.txt`.

### UI layer (V8 coverage captured during smoke + UAT, `npm run coverage:ui`)
| | Lines | Functions | Blocks |
|---|---|---|---|
| `src/renderer` (21 files) | 87.1 % | 74.7 % | 57.9 % |

The UI is exercised end-to-end, not by unit tests. Most uncovered UI code is native-dialog paths (Open/Save As boxes, confirmation prompts) that test automation cannot click, plus rarely used error branches. A component-level UI test harness would be needed to reach 95 % here; see §6.

## 3. Bugs found and fixed

| ID | Severity | Found by | Bug | Fix | Regression test |
|---|---|---|---|---|---|
| BUG-001 | High | Integration | **Find in Files with an invalid regular expression hung forever** ("Searching…" never ended); the error was thrown before the error handler. | Regex compiled inside the handler; error sent to the UI. | `indexer.test` "bad regex reports error"; UAT "BUG-001 regression via UI" |
| BUG-002 | Medium | Integration (leaked process) | **Stopping a user tool, a timed-out text filter, or a terminal killed only the wrapper shell**; the real program kept running in the background. | Process-tree kill (process group on macOS/Linux, `taskkill /T` on Windows), escalating to force-kill. | `errorpaths.test` "BUG-002 regression" |
| BUG-003 | Low | Integration (test process would not exit) | Abandoned large-file transfers kept up to 32 MB in memory for 2 minutes (timer held a reference). | Timer no longer keeps the process alive; buffer released. | Integration suite exits cleanly |
| BUG-004 | High | Code review while writing unit tests | **Regex Replace (document and Replace in Files) silently did nothing for patterns using lookbehind, `^`, `$` or `\b`**, because each replacement re-matched the matched text out of context. | New tested `expandReplacement` / `replaceAllText` working from the real match (supports `$&`, `$1`, `$<name>`, `\1`, `\U…\E`). | `branches.test` "BUG-004 regression"; UAT lookbehind replace via the UI |
| BUG-005 | Low | Unit | Java Ctrl+Click: members of `var` locals (`var p = new Point(); p.sum()`) could not be resolved. | Type inferred from `new Type(...)` or a cast. | `branches.test` "BUG-005 regression" |
| BUG-006 | Low | Unit | Markdown preview ignored hard line breaks (two trailing spaces). | Rendered as `<br>`. | `branches.test` markdown |
| BUG-007 | High | Integration | **"Open in External Terminal" could crash the whole app** when the terminal program was missing (e.g. no gnome-terminal on Linux); the fallback spawn had no error handler. | Every candidate spawn handles errors; candidates tried in order (Windows Terminal → cmd; Terminal.app; x-terminal-emulator → gnome-terminal → konsole → xterm). | `errorpaths.test` "BUG-007 regression" (all 3 platforms) |
| BUG-008 | High | Integration | **Any unexpected failure in search, Java indexing or the Large File Viewer was swallowed**, leaving the UI waiting forever. | All indexer operations report failures to the UI. | `errorpaths.test` |
| BUG-009 | Medium | Coverage analysis + integration | **Large File Viewer: a line longer than 1 MB was shown as several lines**, so every later line number was wrong. | The rest of an over-long line is skipped after truncation. | `errorpaths.test` "BUG-009 regression" (3 MB line) |
| BUG-010 | **Critical** | UAT (real keystrokes) | **"Play Macro to End of File" froze the app** and kept typing into the last line when the macro ended with a cursor move that could not pass the end of the file (the most common macro). | Playback stops once an iteration starts on the last line twice. | `branches.test` "BUG-010 regression"; UAT-J3 |
| BUG-011 | Medium | UAT | **Ctrl+B (Toggle Side Bar) did nothing**: the layout was re-applied from stale settings. | Layout applied after settings are saved. | UAT "toggle side bar" |
| BUG-012 | Low | UAT | Toggle Comment (Ctrl+/) did nothing if used right after opening a file of a language not used before (comment syntax loads asynchronously). | Language configuration is loaded before comment/indent/format/fold actions run, and pre-loaded on open. | UAT "comment toggle" |
| BUG-013 | Low | UAT console monitor | Internal editor errors after closing a split or a Compare view; the "Compare with Saved" disk copy leaked memory. | Editor groups and the compare editor are reused instead of destroyed; compare model disposed on close. | UAT (zero errors in affected steps) |
| BUG-014 | Low | UAT command sweep | Internal "occurrence request" errors when switching to Hex/Preview or closing a JavaScript file. | Highlighting paused before a document is detached; disposal delayed until language-worker requests settle. | UAT command sweep |
| REG-015 | High (introduced and caught during this cycle) | Regression run | The first BUG-014 fix disposed a document's text if the same file was closed and reopened within 1.5 s → blank editor. | Text is disposed only when no open document uses it. | Smoke "REG-015" |

Totals: **1 critical, 5 high, 3 medium, 6 low**. All fixed and covered by regression tests. Every suite was re-run after the last fix.

Test-harness defects found and corrected along the way (not product bugs): 4 wrong expected values in new tests, wrong chord keys in UAT (`Ctrl+K F`, not `Ctrl+K Ctrl+F`), the UAT driver not sending a character event for Enter, and a fixture that was smaller than intended.

## 4. UAT journeys (all pass, real input)
- **J1** 40 MB log: open, search "ERROR needle", click the hit, line revealed.
- **J2** bookmark lines matching a search, delete them in one step, save, and the file is still byte-exact Windows-1252.
- **J3** record a macro with real keystrokes (Ctrl+Shift+R … Ctrl+Shift+R), play it to the end of the file.
- **J4** user tool on Ctrl+1, clickable `file:line:col` output jumps to the line.
- **J5** Java: real **Ctrl+Click** on a class, Ctrl+Click on a method through a field's type, F12 on a static call, Alt+Left twice, Ctrl+Click on a JDK type does nothing (no wrong guess).
- Plus: block select, overtype, multi-cursor, comment, duplicate/move line, column editor, sort dialog, case change + undo, clips, clipboard history, Quick Open, Go to Line, palette, Ctrl+Tab, split/clone, side bar/panel toggles, zoom, regex replace, Find in Files and click a result, text filter tool, Basic terminal, Save of an untitled file, external-change reload and dirty-file banner, reopen with encoding, settings dialog, shortcut remapping, hex view toggle, statistics, and the command sweep.

## 5. Known issues (open)
| Item | Impact |
|---|---|
| One message logged inside Monaco's bundled JavaScript/TypeScript worker ("Unexpected error during occurrence request") can still appear once during the command sweep when a JavaScript file is closed while a highlight request is pending. | None visible (console only). It is in the third-party worker; reproduced only in the full sweep. |
| Windows `.exe`/`.msi` and macOS packages were built on Linux and verified structurally (valid PE/MSI/Mach-O, identical app code, ad-hoc signature on macOS). They were **not executed on Windows or macOS** in this cycle. | Run UAT on a Windows 10/11 and a macOS 13+ machine before release (the CI workflow in `.github/workflows/release.yml` can do this). |
| Native OS dialogs (Open, Save As, confirmation boxes) cannot be clicked by the automation. Their callers are covered; the dialogs themselves are OS components. | Manual check recommended. |

## 6. Recommendations
1. Run the UAT suite on real Windows and macOS machines (needs a display; GitHub Actions `windows-latest`/`macos-latest` runners work).
2. To lift UI coverage from 87/75/58 % to 95 %, add component tests for the renderer, mounting Monaco in a headless Electron window per feature, and keep the coverage gate in CI.
3. Code-sign both platforms before external distribution.
