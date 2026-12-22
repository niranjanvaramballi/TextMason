# TextMason

*Shape Your Text. Your Way.*

TextMason is a desktop code and text editor for Windows, macOS and Linux. It brings together a command palette, split editors, an integrated terminal, language intelligence, a debugger and full Git with power tools such as column editing, macros, a clip library, 28 encodings, huge-file viewing and user tools. Ctrl+Click Java navigation is built in, with no plugins needed.

![TextMason](docs/screens/01-editor-overview.png)

Built with Rust, Tauri and the Monaco editor (MIT). The code is original and clean-room; see `docs/SPEC.md` §3 for the IP rules.

---

## Screenshots

| | |
|---|---|
| <img src="docs/screens/01-editor-overview.png" width="440" alt="Editor with the file explorer, syntax highlighting and minimap"><br>Editor with the file explorer, syntax highlighting and minimap | <img src="docs/screens/02-command-palette.png" width="440" alt="Command palette: every command, searchable"><br>Command palette: every command, searchable |
| <img src="docs/screens/03-language-intelligence.png" width="440" alt="Code completion from a language server"><br>Code completion from a language server | <img src="docs/screens/04-integrated-terminal.png" width="440" alt="Integrated terminal running Git"><br>Integrated terminal running Git |
| <img src="docs/screens/05-source-control.png" width="440" alt="Source Control: changes, commit message and compare with HEAD"><br>Source Control: changes, commit message and compare with HEAD | <img src="docs/screens/06-git-history-graph.png" width="440" alt="Git history graph with branches and tags"><br>Git history graph with branches and tags |
| <img src="docs/screens/07-find-in-files.png" width="440" alt="Find in Files with results grouped by file"><br>Find in Files with results grouped by file | <img src="docs/screens/08-debugger.png" width="440" alt="Debugger paused at a breakpoint: call stack, variables, breakpoints"><br>Debugger paused at a breakpoint: call stack, variables, breakpoints |
| <img src="docs/screens/09-merge-conflict.png" width="440" alt="Three-way merge view for a Git conflict"><br>Three-way merge view for a Git conflict | <img src="docs/screens/10-spell-check.png" width="440" alt="Spell check with suggested fixes"><br>Spell check with suggested fixes |
| <img src="docs/screens/11-markdown-preview.png" width="440" alt="Live Markdown preview"><br>Live Markdown preview | <img src="docs/screens/12-compare-side-by-side.png" width="440" alt="Side-by-side compare of two files"><br>Side-by-side compare of two files |
| <img src="docs/screens/13-light-theme-column-select.png" width="440" alt="Light theme with a column (multi-line) selection"><br>Light theme with a column (multi-line) selection | <img src="docs/screens/14-hex-view.png" width="440" alt="Hex view for binary files"><br>Hex view for binary files |
| <img src="docs/screens/15-extensions.png" width="440" alt="Extensions: installed language and command extensions"><br>Extensions: installed language and command extensions | |

---

## Installation files

Version 0.2.0, the first release built on the new Rust engine. Download the file for your system from the repository's **Releases** page.

| File | System | What it is | Size |
|---|---|---|---|
| `TextMason_0.2.0_x64-setup.exe` | Windows 10/11, 64-bit | Standard installer, no admin rights needed. **Most people should use this.** | 6 MB |
| `TextMason_0.2.0_x64_en-US.msi` | Windows 10/11, 64-bit | MSI package for company or managed installs (Group Policy, Intune, SCCM) | 7 MB |
| `TextMason_0.2.0_x64-portable.zip` | Windows 10/11, 64-bit | Portable version: no installer, no admin rights; settings stay in its own folder (USB stick) | 8 MB |
| `TextMason_0.2.0_aarch64.dmg` | macOS 10.15+, Apple Silicon (M1–M4) | Disk image | 7 MB |
| `TextMason_0.2.0_x64.dmg` | macOS 10.15+, Intel | Disk image | 7 MB |
| `TextMason_0.2.0_amd64.deb` | Debian, Ubuntu, Mint (64-bit) | Package | 8 MB |
| `TextMason-0.2.0-1.x86_64.rpm` | Fedora, RHEL, openSUSE (64-bit) | Package | 8 MB |

TextMason uses the web view already built into your system (WebView2 on Windows, WebKit on macOS, WebKitGTK on Linux), which keeps the installers small. On Windows 10 the installer downloads WebView2 if it is missing; Windows 11 already has it.

> **Unsigned builds.** Version 0.2.0 is not yet code-signed, so Windows and macOS show a warning the first time you open it. The steps below show how to get past it.

---

## Installation setup

### Windows: installer (.exe)
1. Double-click `TextMason_0.2.0_x64-setup.exe`.
2. If **"Windows protected your PC"** appears, click **More info**, then **Run anyway**.
3. Finish the wizard, then start TextMason from the Start menu.

To uninstall: **Settings → Apps → Installed apps → TextMason → Uninstall**.

### Windows: MSI (.msi)
- Interactive: double-click the file and follow the prompts.
- Silent install (admin Command Prompt):
  ```
  msiexec /i TextMason_0.2.0_x64_en-US.msi /qn
  ```
- Silent uninstall:
  ```
  msiexec /x TextMason_0.2.0_x64_en-US.msi /qn
  ```

### Windows: portable (.zip)
1. Right-click `TextMason_0.2.0_x64-portable.zip` → **Extract All…** and pick any folder you can write to (for example a USB stick or `Documents\TextMason`).
2. Double-click `textmason.exe` in that folder. If **"Windows protected your PC"** appears, click **More info**, then **Run anyway**.
3. Settings, recent files, extensions and unsaved work are kept in the `data` folder next to `textmason.exe`. Keep the file named `portable` beside it: without it TextMason uses the normal per-user settings folder.

Nothing is written to the registry or the Start menu. To remove it, close TextMason and delete the folder. The portable version needs the WebView2 Runtime, which Windows 11 and up-to-date Windows 10 already have; otherwise install it from [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).

### macOS (.dmg)
1. Download the disk image for your Mac (**Apple menu → About This Mac**: "Apple M…" means Apple Silicon, "Intel" means Intel).
2. Open the `.dmg` and drag `TextMason.app` into **Applications**.
3. First launch: open TextMason once; when macOS blocks it, go to **System Settings → Privacy & Security** and click **Open Anyway**. Or run:
   ```
   xattr -dr com.apple.quarantine /Applications/TextMason.app
   ```

### Linux (.deb / .rpm)
```bash
sudo apt install ./TextMason_0.2.0_amd64.deb      # Debian, Ubuntu, Mint
sudo dnf install ./TextMason-0.2.0-1.x86_64.rpm   # Fedora, RHEL
```
The package manager installs WebKitGTK if it is not already there.

### Upgrading from 0.1.0
The first time 0.2.0 starts, it copies your settings, unsaved files, backups, personal dictionary and trusted folders from 0.1.0. The old copies are left where they were, and nothing already set in 0.2.0 is overwritten. Extensions are not copied; install them again so you can confirm their permissions. The portable version always starts with its own settings.

### Optional: Node.js for extensions
Extensions are written in JavaScript and need [Node.js](https://nodejs.org) 22.15 or newer. Everything else in TextMason works without it. If Node.js is installed somewhere unusual, set `node.path` in Settings.

### Optional: set up Git
TextMason uses the Git installed on your computer. It looks on PATH and in the standard install folders (Git for Windows, GitHub Desktop, Scoop, Homebrew, the Xcode Command Line Tools), so Git works in TextMason even when it is not on your PATH. **Git: Show Git Version** shows which Git it uses; **Git: Locate Git Executable…** (or the `git.path` setting) picks one by hand.
1. Install Git: [git-scm.com](https://git-scm.com), or on Windows `winget install --id Git.Git -e --source winget`. Keep the installer's PATH option ("Git from the command line and also from 3rd-party software") and Git Credential Manager.
2. **Close TextMason completely and reopen it** so it picks up the new PATH.
3. In the TextMason terminal (``Ctrl+` ``):
   ```
   git --version
   git config --global user.name "Your Name"
   git config --global user.email "you@example.com"
   ```
4. Open a repository folder, or run **Git: Clone…** from the command palette (`Ctrl+Shift+P`). Choose **Trust Folder** when asked.

If `git` is "not recognized" in a terminal outside TextMason, Git is not on PATH. Add it for the current window with `$env:Path += ";C:\Program Files\Git\cmd"`, then make it permanent:
```
[Environment]::SetEnvironmentVariable("Path", [Environment]::GetEnvironmentVariable("Path","User") + ";C:\Program Files\Git\cmd", "User")
```
Then restart TextMason.

### Optional: language features and debugging
Code intelligence and debugging use the standard language servers and debug adapters for each language, installed separately (for example `typescript-language-server`, `pyright`, `gopls`, `rust-analyzer`, `jdtls`, `debugpy`). TextMason finds them on PATH; configure others in the `lsp.servers` setting and `.textmason/launch.json`.

---

## Features

| Area | Feature | Details |
|---|---|---|
| **Editing** | Syntax highlighting | 80+ languages, plus your own via User Defined Languages |
| | Multi-cursor and code folding | Multiple carets, fold regions, minimap, bracket matching |
| | Column (block) editing | Alt+Shift+drag, Block Select Mode, Column Editor for text and number sequences (decimal, hex, octal, binary) |
| | Macros | Record, play, play to end of file, save by name |
| | Clip Library | Named snippets with `$SEL$` / `$CARET$` placeholders; clipboard history (`Ctrl+Shift+V`); snippets with tab stops |
| | Text tools | Multi-key sort, remove duplicates, case conversion, trim, join/split lines, encode/decode |
| | Spell check | Prose, code comments and strings; suggestions and personal dictionary; works offline |
| | Bookmarks and outline | Bookmark lines, outline / function list, go to line |
| **Files** | Encodings | Detects BOM, UTF-8, UTF-16, Windows-1252; reopen or save in 28 encodings |
| | Line endings | Convert between CRLF, LF and CR |
| | Safe opening | Files that don't decode cleanly open read-only, so a save can't damage hidden bytes |
| | `.editorconfig` | Indentation, line endings, charset, trimming, final newline |
| | Large files | Viewer for files over 32 MB: instant first page, go to line, search |
| | Hex View | Binary files open in hex; toggle any file with `Ctrl+K H` |
| | Hot exit and session restore | Unsaved work (including untitled documents), folder, tabs, splits and carets come back after restart |
| | Safe save | Backups of previous versions; changes made outside TextMason are detected |
| **Navigation and search** | Command palette | `Ctrl+Shift+P` runs any command |
| | Quick Open | `Ctrl+P` finds files; `:line` jumps to a line, `@` to a symbol |
| | Split editors | Live clones of the same document, synchronized scrolling |
| | Find and replace | Current document, open documents or a whole folder; regex, case-changing replacements, globs, `.gitignore`-aware |
| | Java navigation | Ctrl+Click / F12 to declarations using a built-in index, no plugin needed |
| **Language intelligence** | Code completion and hover | From any Language Server Protocol server |
| | Go to definition, find references | `F12`, `Shift+F12`, workspace symbols |
| | Rename symbol | `F2` across files |
| | Diagnostics, formatting, code actions | Errors and warnings inline, format document, quick fixes |
| **Debugger** | Launch and attach | Configurations from `.textmason/launch.json`, any Debug Adapter Protocol adapter |
| | Breakpoints | Gutter click, conditional, hit count, logpoints, function and exception breakpoints |
| | Stepping | Continue `F5`, step over `F10`, into `F11`, out `Shift+F11` |
| | Inspection | Call stack, variables, watch expressions, debug console |
| **Terminal** | Integrated terminal | Real pseudo-terminal: PowerShell, cmd, bash, zsh, full-screen programs |
| | Multiple terminals | Choose a shell per terminal; clickable file paths; open in external terminal |
| | User tools | Run compilers and scripts with argument macros; filter selections through commands; clickable error output |
| **Git** | Changes | Source Control view: stage, unstage, discard, commit, amend |
| | Branches | Create, switch, rename, delete, merge, rebase, interactive rebase, cherry-pick, revert, reset |
| | Remotes | Clone, fetch, pull, pull with rebase, push, force-push with lease, publish, sync, manage remotes |
| | History | Blame annotations, file history, commit graph, compare commits and branches |
| | Stash and tags | Create, apply, pop, drop stashes; create, push, delete tags |
| | Conflicts | Three-way merge view; continue, skip or abort merges and rebases |
| | Any command | **Run Git Command…**; sign-in prompts handled inside TextMason |
| | Finds Git automatically | PATH plus the standard install folders; **Locate Git Executable…** or `git.path` to choose |
| **Compare and preview** | Document compare | With the saved version or any other document, inline or side by side |
| | Folder and binary compare | Compare two folders or two binary files |
| | Preview | Live Markdown preview, HTML preview |
| | Print | Syntax colors and line numbers |
| **Extensions** | Install from `.zip` | Commands, languages, grammars, snippets, themes |
| | Permissions | You approve before an extension can run programs or use the network |
| **Security and privacy** | Workspace trust | A new folder's settings, language servers and debug configurations can't run programs until you trust it |
| | Privacy | Sandboxed UI, no telemetry, nothing downloaded or sent unless you ask |
| **Customization** | Themes | Dark, light, high contrast |
| | Settings and keybindings | Settings UI, JSON settings, custom shortcuts (`docs/KEYMAP.md`) |
| | Backup and restore | Settings, keybindings, macros, clips, tools, snippets and languages in one file |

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
