# TextMason

*Shape Your Text. Your Way.*

A desktop code and text editor that combines the modern-editor workflow (command palette, split editors, compare, integrated terminal, language intelligence) with the power tools of classic Windows text editors (column editing, macros, clip library, multi-key sort, encodings, huge files, user tools). It also has **Ctrl+Click Java navigation** built in, with no plugins or language server needed.

Built with Electron + Monaco Editor (MIT). The code is original and clean-room; see `docs/SPEC.md` §3 for the IP rules.

## Documents
| File | What it is |
|---|---|
| `docs/SPEC.md` | Requirements specification v1.0 (feature inventory from four reference editors, phases, NFRs, IP rules, mobile plan) |
| `docs/reviews/BA_REVIEW.md`, `docs/reviews/TECH_ARCH_REVIEW.md` | The two persona reviews of the spec draft; how each finding was handled is in SPEC §12 |
| `docs/TRACEABILITY.md` | Every P1 requirement → module → test, with honest status |
| `docs/USER_GUIDE.md` | How to use the features |
| `docs/KEYMAP.md` | Default keyboard shortcuts |
| `docs/BUILD.md` | Building the Windows/macOS/Linux installers, signing, CI |
| `docs/TEST_REPORT.md` | Test results, coverage, and the bug log (found → fixed → regression test) |

## Run from source
```bash
npm install
npm start
```
Requires Node.js 20+ (22 recommended).

## Test
```bash
npm test                 # 72 unit + integration tests
npm run test:junit       # same, JUnit XML in reports/junit.xml
npm run test:coverage    # coverage with a hard 95 % gate (lines, branches, functions); LCOV in reports/lcov.info
node scripts/make-fixtures.js /tmp/fx
TEXTMASON_SMOKE=test/e2e/smoke.js TEXTMASON_SMOKE_OUT=reports/smoke.json TEXTMASON_HEADLESS=1 npx electron .     # 32 end-to-end checks
TEXTMASON_UAT=test/uat/uat.mjs TEXTMASON_SMOKE_OUT=reports/uat.json TEXTMASON_COVERAGE=reports/renderer-coverage.json npx electron .   # UAT with real keyboard/mouse input + UI coverage
npm run coverage:ui      # UI coverage table from the UAT run
```
Results of the last full run: `docs/TEST_REPORT.md`.

## Build installers
```bash
npm run dist:win     # on Windows: .exe (NSIS) + .msi + .zip
npm run dist:mac     # on macOS:   .dmg + .zip (Intel + Apple Silicon)
npm run dist:linux   # AppImage
```
See `docs/BUILD.md` for code signing and the GitHub Actions workflow that builds all three on native runners.

## Layout
```
src/main/       Electron main process: windows, textmason:// protocol, IPC, safe save, watchers, stores, tools, terminal
src/indexer/    Utility process: Find in Files, Java symbol index, Large File Viewer indexing
src/preload/    The only bridge between the sandboxed UI and the OS (window.textmason)
src/core/       Pure logic, unit tested: text tools, encodings, Java symbols, UDL, macros, outline, markdown, editorconfig
src/renderer/   Workbench UI (vanilla ES modules on Monaco)
test/           Unit tests and end-to-end smoke/restore scripts
build/          Icon, NSIS and MSI installer sources, macOS entitlements
```
