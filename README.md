# TextMason

*Shape Your Text. Your Way.*

TextMason is a desktop code and text editor for Windows, macOS and Linux. It pairs the workflow of a modern editor (command palette, split editors, integrated terminal, language intelligence, debugger, full Git) with the power tools of classic Windows text editors (column editing, macros, clip library, encodings, huge files, user tools). Ctrl+Click Java navigation is built in, with no plugins needed.

Built with Electron and the Monaco editor (MIT). The code is original and clean-room; see `docs/SPEC.md` §3 for the IP rules.

---

## Installation files

Version 0.1.0. Download the file for your system from the repository's **Releases** page.

| File | System | What it is | Size |
|---|---|---|---|
| `TextMason-Setup-0.1.0-x64.exe` | Windows 10/11, 64-bit | Standard installer. **Most people should use this.** | 109 MB |
| `TextMason-0.1.0-x64.msi` | Windows 10/11, 64-bit | MSI package for company or managed installs (Group Policy, Intune, SCCM) | 160 MB |
| `TextMason-0.1.0-win-x64.zip` | Windows 10/11, 64-bit | Portable: unzip and run, no installation and no admin rights | 147 MB |
| `TextMason-0.1.0-mac-arm64.zip` | macOS 11+, Apple Silicon (M1–M4) | App in a zip | 119 MB |
| `TextMason-0.1.0-mac-x64.zip` | macOS 11+, Intel | App in a zip | 125 MB |
| `TextMason-0.1.0-linux-x86_64.AppImage` | Linux, 64-bit | Single-file app, runs on most distributions | 100 MB |

> **Unsigned builds.** Version 0.1.0 is not yet code-signed, so Windows and macOS show a warning the first time you open it. The steps below show how to get past it. Signed builds will remove the warning.

---

## Installation setup

### Windows: installer (.exe)
1. Double-click `TextMason-Setup-0.1.0-x64.exe`.
2. If **"Windows protected your PC"** appears, click **More info**, then **Run anyway**.
3. Choose the install folder (or keep the default) and finish the wizard.
4. Start TextMason from the Start menu or the desktop shortcut.

To uninstall: **Settings → Apps → Installed apps → TextMason → Uninstall**.

### Windows: MSI (.msi)
- Interactive: double-click the file and follow the prompts.
- Silent install (admin Command Prompt):
  ```
  msiexec /i TextMason-0.1.0-x64.msi /qn
  ```
- Silent uninstall:
  ```
  msiexec /x TextMason-0.1.0-x64.msi /qn
  ```

### Windows: portable (.zip)
1. Right-click the zip → **Extract All…** and pick a folder, such as `C:\Tools\TextMason`.
2. Run `TextMason.exe` from that folder. SmartScreen may ask once; click **More info → Run anyway**.
3. To remove it, delete the folder.

### macOS (.zip)
1. Download the zip for your Mac (**Apple menu → About This Mac**: "Apple M…" means Apple Silicon, "Intel" means Intel).
2. Double-click the zip to unpack `TextMason.app`, then drag it into **Applications**.
3. First launch only: right-click `TextMason.app` → **Open** → **Open**. If macOS still blocks it, go to **System Settings → Privacy & Security** and click **Open Anyway**, or run:
   ```
   xattr -dr com.apple.quarantine /Applications/TextMason.app
   ```

### Linux (.AppImage)
```bash
chmod +x TextMason-0.1.0-linux-x86_64.AppImage
./TextMason-0.1.0-linux-x86_64.AppImage
```
If it reports a missing `libfuse.so.2`, install FUSE 2 (Ubuntu/Debian: `sudo apt install libfuse2`; on Ubuntu 24.04 and later the package is `libfuse2t64`).

### Optional: set up Git
TextMason uses the Git installed on your computer.
1. Install Git: [git-scm.com](https://git-scm.com), or on Windows `winget install --id Git.Git -e --source winget`. Keep the installer's PATH option ("Git from the command line and also from 3rd-party software") and Git Credential Manager.
2. **Close TextMason completely and reopen it** so it picks up the new PATH.
3. In the TextMason terminal (``Ctrl+` ``):
   ```
   git --version
   git config --global user.name "Your Name"
   git config --global user.email "you@example.com"
   ```
4. Open a repository folder, or run **Git: Clone…** from the command palette (`Ctrl+Shift+P`). Choose **Trust Folder** when asked.

If `git` is "not recognized" in PowerShell, Git is not on PATH. Add it for the current window with `$env:Path += ";C:\Program Files\Git\cmd"`, then make it permanent:
```
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path","User") + ";C:\Program Files\Git\cmd", "User")
```
Then restart TextMason.

### Optional: language features and debugging
Code intelligence and debugging use the standard language servers and debug adapters for each language, installed separately (for example `typescript-language-server`, `pyright`, `gopls`, `rust-analyzer`, `jdtls`, `debugpy`). TextMason finds them on PATH; configure others in the `lsp.servers` setting and `.vscode/launch.json`.

---

## Features

### Editing
- Monaco editor: syntax highlighting for 80+ languages, multi-cursor, code folding, minimap, bracket matching, IntelliSense-style completion
- Column (block) editing: Alt+Shift+drag, Block Select Mode, and a Column Editor that inserts text or number sequences (decimal, hex, octal, binary)
- Macros: record, play, play to end of file, save by name
- Clip Library with `$SEL$` / `$CARET$` placeholders, clipboard history (`Ctrl+Shift+V`), language snippets with tab stops
- Text tools: sort (multi-key), remove duplicates, case conversion, trim, join/split lines, encode/decode, and more
- Spell check for prose and for code comments and strings: suggestions, personal dictionary, works offline
- Bookmarks, go to line, outline / function list, User Defined Languages

### Files and encodings
- Detects BOMs, UTF-8, UTF-16 and Windows-1252; reopen or save in 28 encodings; convert CRLF / LF / CR
- Files that don't decode cleanly open read-only, so a save can't damage bytes you can't see
- `.editorconfig` support
- Large File Viewer for files over 32 MB (instant first page, go to line, search) and Hex View for binary files
- Hot exit: unsaved work, including untitled documents, is kept across restarts; the session (folder, tabs, splits, carets) is restored
- Safe save with backups; external changes detected and reloaded

### Navigation and search
- Command palette (`Ctrl+Shift+P`), Quick Open (`Ctrl+P`, with `:line` and `@symbol`)
- Split editors with live clones and synchronized scrolling
- Find and replace in the current document, all open documents, or a folder: regex, `\U…\E` case changes, `.gitignore`-aware, globs
- Java Ctrl+Click navigation with a built-in index (no plugin or language server needed)

### Language intelligence (LSP)
- Completion, hover, signature help, go to definition, find references (`Shift+F12`), rename symbol (`F2`), diagnostics, formatting, code actions, workspace symbols
- Works with any Language Server Protocol server; servers from a workspace only run after you trust the folder

### Debugger
- Debug Adapter Protocol client: launch and attach configurations from `.vscode/launch.json`
- Breakpoints (click the gutter), conditional and function breakpoints, exception breakpoints
- Step over / into / out (`F10` / `F11` / `Shift+F11`), continue (`F5`), call stack, variables, watch, debug console

### Terminal
- Full integrated terminal (xterm.js with a real pseudo-terminal): PowerShell, cmd, bash, zsh and full-screen programs
- Multiple terminals, resizing, clickable file paths, open in external terminal
- User tools: run compilers and scripts with argument macros, filter selections through commands, clickable error output

### Git
- Source Control view: stage, unstage, discard, commit, amend
- Branches: create, switch, rename, delete, merge, rebase, interactive rebase, cherry-pick, revert, reset
- Remotes: clone, fetch, pull, pull with rebase, push, force-push with lease, publish, sync, manage remotes
- Stash, tags, blame annotations, file history, commit graph, compare commits and branches
- Merge conflict resolution in a three-way merge view; continue, skip or abort merges and rebases
- **Run Git Command…** for anything else; sign-in prompts handled inside TextMason

### Compare, preview, print
- Compare a document with its saved version, or any two documents, inline or side by side
- Folder compare and binary compare
- Live Markdown preview, HTML preview
- Print with syntax colors and line numbers

### Extensions
- Install extensions from `.zip` packages: commands, languages, grammars, snippets, themes
- Permission prompts before an extension can run programs or use the network
- Guide and examples: `docs/EXTENSIONS.md`, `docs/examples/extensions/`

### Security and privacy
- Workspace trust: a new folder's settings, tasks, language servers and debug configurations can't run programs until you trust the folder
- Sandboxed UI, no telemetry; nothing is downloaded or sent unless you ask

### Customization
- Dark, light and high-contrast themes; settings UI and JSON settings; customizable keybindings (`docs/KEYMAP.md`)
- Back up and restore all settings, keybindings, macros, clips, tools, snippets and languages in one file

A full feature-by-feature comparison is in `docs/TextMason-Feature-Support.xlsx`.

---

## For developers

### Run from source
```bash
npm install
npm start
```
Requires Node.js 20+ (22 recommended).

### Test
```bash
npm test               # unit and integration tests
npm run test:coverage  # coverage with a hard 95% gate (lines, branches, functions)
npm run verify         # full release gate: tests + coverage, smoke and UAT
```
Results: `reports/verify-summary.json`, JUnit XML in `reports/junit.xml`.

### Build installers
```bash
npm run release        # release gate, then installers for every platform
npm run package        # installers only (refuses to run unless the gate passed after the last code change)
```
Code signing, per-platform builds and CI are described in `docs/BUILD.md`.

### Documents
| File | What it is |
|---|---|
| `docs/USER_GUIDE.md` | How to use the features |
| `docs/KEYMAP.md` | Default keyboard shortcuts |
| `docs/EXTENSIONS.md` | Writing extensions |
| `docs/BUILD.md` | Building, signing and packaging |
| `docs/SPEC.md` | Requirements specification |
| `docs/TRACEABILITY.md` | Requirements → code → tests |
| `docs/TEST_REPORT.md` | Test results and bug log |

### Layout
```
src/main/       Main process: windows, IPC, files, Git, terminal, LSP, debugger, extensions, spell check, trust
src/indexer/    Background process: Find in Files, Java symbol index, Large File Viewer
src/preload/    The only bridge between the sandboxed UI and the OS
src/core/       Pure logic, unit tested
src/renderer/   Workbench UI on Monaco
test/           Unit, integration, smoke and UAT suites
build/          Icon, installer sources, macOS entitlements
```

## License
See `LICENSE`. Third-party licenses are listed in `THIRD_PARTY_NOTICES.md`.
