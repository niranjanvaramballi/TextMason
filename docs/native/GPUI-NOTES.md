# GPUI notes

How the app uses GPUI, the GPU UI framework from the Zed editor, and how `native/` is built up. Since version 0.4.0
this is the app; up to 0.3.0 the UI was JavaScript in a web view. Facts about GPUI checked on 2026-12-19.

## How GPUI is consumed

- GPUI now has its own repository, `github.com/zed-industries/gpui`, and is published on crates.io from there.
  Before this, apps had to use a git dependency on the Zed monorepo with a pinned `rev`. That is no longer needed.
- The current release is **`gpui` 0.3.0**, with **`gpui_platform` 0.3.0**, which picks the OS backend.
  `gpui_platform::application()` returns an `Application` for the current OS.
- We pin both to exact versions (`=0.3.0`). GPUI is pre-1.0 and says breaking changes can come in any release, so
  upgrades are deliberate.
- There is no promise about a minimum Rust version: GPUI follows the newest stable Rust. CI uses
  `dtolnay/rust-toolchain@stable`.
- The framework is a family of crates that come in as dependencies: `gpui_platform_{linux,macos,windows,web,ios}`,
  `gpui_renderer_wgpu` (Linux), `gpui_renderer_d3d11` (Windows), plus `gpui_macros`, `gpui_sum_tree`, `gpui_util`
  and others.

## Licences

- Every `gpui*` crate is **Apache-2.0**.
- We use **none** of Zed's GPL/AGPL crates (`editor`, `language`, `workspace`, `project`, `ui`, `theme`, ...). The
  text editor, the workbench layout, the themes and the icons are our own code in `native/`.
- The full dependency tree on Linux (≈590 packages) was checked with `cargo metadata`. Every licence is permissive:
  MIT, Apache-2.0, BSD-2/3, ISC, Zlib, Unicode-3.0, CC0, MPL-2.0 (only `option-ext`) and BSL-1.0.
  - `self_cell` is "Apache-2.0 OR GPL-2.0-only", and we use it under Apache-2.0.
  - There is no GPL-only, LGPL or AGPL crate.
- Other crates the native app adds:
  - `ropey` (MIT): the text buffer.
  - `tree-sitter` (MIT) and the grammar crates for Rust, JavaScript, TypeScript/TSX, Python, JSON, Markdown and
    Java (all MIT).
  - `regex` (MIT/Apache).
  - `rfd` (MIT): message boxes.
  - `futures` and `anyhow` (MIT/Apache).

## Platform requirements

| OS | Window system | Renderer | Build needs |
| --- | --- | --- | --- |
| Linux | X11 and Wayland (both enabled) | wgpu on Vulkan | `libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev libfreetype-dev`. At run time it needs a Vulkan driver (`libvulkan1` plus the GPU driver, or Mesa's software rasteriser). |
| Windows | Win32 | Direct3D 11 | MSVC and the Windows SDK, which the GitHub runners already have. Text uses DirectWrite. |
| macOS | AppKit | Metal | Xcode, for the Metal shader compiler. |

GPUI also targets WebAssembly and has experimental iOS support. We do not use either.

## Does it build here?

This container has 2 cores, no GPU and Rust 1.97. The answer is yes, with one local workaround.

- Rust 1.97 is one release too old for gpui 0.3.0, which uses `std::mem::DropGuard` and `str::trim_prefix`. Both
  APIs became stable after 1.97, and `rustup` cannot reach `static.rust-lang.org` from this container.
- Local builds therefore use the script `/tmp/native-env.sh`, which is not committed:

  ```sh
  export RUSTC_BOOTSTRAP=1
  export RUSTFLAGS="-Zcrate-attr=feature(drop_guard,trim_prefix_suffix) -Aunused_features -Astable_features"
  export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0   # disk is tight here
  ```

  The repository does **not** contain this workaround. CI and developer machines with the current stable Rust need
  nothing special.
- Size of the first debug build (gpui, wgpu, naga, tree-sitter grammars and all the service crates): about
  2.5 GB in `target/`.
- **Rendering under Xvfb works.** We used Mesa's software Vulkan driver (`mesa-vulkan-drivers`, llvmpipe). The
  screenshots below come from the real app in this container, driven with `xdotool`.

## Testing

- GPUI ships a test platform. `gpui::TestAppContext` and `VisualTestContext` are enabled with the crate feature
  `test-support`.
- These tests run headless: no display, no GPU. They draw real frames through the element tree, dispatch real key
  bindings (`simulate_keystrokes`), send text input (`simulate_input`), send clicks (`simulate_click`) and answer
  native prompts and file dialogs (`simulate_prompt_answer`, `simulate_new_path_selection`).
- `native/src/ui/workbench_tests.rs` uses all of these. The tests reach the real file service on its tokio runtime,
  so they call `executor().allow_parking()` and wait with a polling helper.

## Architecture of `native/`

- The service crates (`tm-files`, `tm-search`, `tm-git`, `tm-term`, `tm-spell`, `tm-lsp`, `tm-dap`, `tm-ext`,
  `tm-ai`, `tm-remote`, `tm-trust`) are linked in-process. `services::route` passes a channel to the crate
  that owns it, and `Services::call` runs a channel on a tokio runtime. The returned future can be awaited from GPUI's
  executor. There is no IPC layer.
- `host::NativeHost` implements `tm_core::Host`:
  - `emit` sends into a channel that the workbench drains.
  - `user_data` is the folder that versions up to 0.3.0 used (portable marker, otherwise
    `<data dir>/com.textmason.app`), so an upgrade keeps everything.
  - `ask` shows an `rfd` message box on Windows and macOS. On Linux, where `rfd` needs `zenity`, the window shows the
    question (`Workbench::on_question`).
- Starting and ending:
  - `instance.rs`: one running program per settings folder. A later start sends its paths and positions to the first
    through a private socket or pipe (`instance.lock`, `instance.json` in the settings folder) and ends.
  - `win_state.rs`: place, size and maximised state in `window-state.json`, checked against the connected screens.
    `ui/x11_place.rs` puts them into effect on X11, where window managers place new windows themselves.
  - `startup.rs`: a message box when no window can open, for example without a graphics driver.
- Pure, unit-tested layers:
  - `editor/`: rope, selections, multiple cursors, undo/redo, find/replace.
  - `syntax.rs`: tree-sitter, incremental, highlights only the visible lines.
  - `document.rs`: encoding, BOM and line-ending round trip.
  - `workspace.rs`: explorer tree, tabs, fuzzy filter for the palette.
  - `state.rs`: focus routing, palette, find bar, scrolling.
  - `theme.rs`: dark and light themes as Rust constants, with a contrast test.
  - `text/`, `editor/commands.rs`: the Text and Edit menu transforms, hashes and conversions, JavaScript-style replacement.
  - `languages.rs`, `udl.rs`, `file_rules.rs`, `outline.rs`, `spell_words.rs`: language modes, user-defined languages,
    `.editorconfig` and document classes, symbols by pattern, words worth a spell check.
  - `groups.rs`, `look.rs`: one or two editor groups over shared documents; view settings, zoom, overtype, block select.
    `OpenDoc` holds the view of the group with the keyboard; the other group's view waits in `Document::parked`.
  - `macros.rs`, `tooling.rs`, `menu.rs`, `keymap.rs`: macro steps, user tool command lines, the menu tree with the command
    ids, and the user's own shortcuts.
- GPUI layer in `ui/`:
  - `workbench.rs`: layout, mouse, async open and save, text input and IME through `EntityInputHandler`.
  - `editor_element.rs`: a custom `Element` that shapes and paints only the visible lines.
  - `actions.rs`: one table of commands with palette titles and per-platform key bindings. A title's part after ": " is the
    label in `menu.rs`, which is how ids, menus, macros and shortcuts find a command.
  - `editing.rs` holds the state of the File, Edit, Search, View, Text, Language, Tools and Help commands; they are in
    `files`, `text_commands`, `find_panel`, `navigate`, `view_commands`, `large_view`, `macros_view`, `user_tools`, `clips`,
    `side_views`, `spell_view`, `stores`, `menu_bar` and `help`.
  - `panes.rs`: tabs that are not documents (`diff_pane`, `changes_pane`, `merge_pane`, `graph_pane`, `rebase_pane`,
    `hex_pane`, `large_view`) and `Tools`, the state of these features. `flow.rs` writes a command with questions as
    straight-line async code; `quick_pick`, `results_view`, `notices` and `context_menu` are what such commands show.
  - `ext_host.rs`: the extension host's requests, and what extensions add (`ext_points.rs` reads the manifests' part,
    `monarch.rs` runs their grammars). `preview_pane.rs` draws `markdown.rs` blocks beside the editor.
  - `breadcrumbs.rs`: the bar above the text with the file's folders and the symbols around the caret (the patterns of
    `outline.rs`, looked for again at most every half second). A click leads to the explorer or the list of symbols.
  - `peek.rs`: where a name is defined (language server, else the Java index), and the Peek Definition panel. The editor
    leaves room for it between two rows (`EditorLayout::gap`); use `row_top` and `row_at` to go between rows and pixels.
  - `java_view.rs`: the Java index of the open folder (`java.*` channels of `tm-search`). `occurrences.rs` marks the other
    uses of the name at the caret, and `tab_menu.rs` is the menu of the document tabs.
  - `assets.rs`: SVG icons embedded in the binary.

## Build and run

```sh
# Linux system libraries (Ubuntu); Windows and macOS need nothing beyond the usual toolchains
sudo apt-get install -y libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libvulkan1 libfontconfig-dev libfreetype-dev

cargo run -p textmason-native -- [FOLDER] [FILE...]   # a folder opens in the explorer, files open in tabs
cargo test -p textmason-native --features test-support  # unit tests plus the headless GPUI UI tests
cargo build --release -p textmason-native
```

## Measurements (Linux x86-64, this container)

- Release binary (`opt-level = "z"`, fat LTO, stripped; workspace release profile):
  - **27.7 MB** uncompressed (27,712,544 bytes)
  - 10.1 MB gzip -9, 7.3 MB xz -9
  - It links every service crate, including the SSH/FTP stack, git, LSP/DAP and AI.
  - The only shared libraries it is linked against are libxcb, libxkbcommon(-x11) and libc. Vulkan and fontconfig
    are loaded at run time.
  - It needs no web view runtime.
- Clean release build: 9.5 minutes on 2 cores.
- Opening a 78 MB, 1,000,000-line file:
  - About 2 seconds from launch until the window shows it, with the release build on software Vulkan.
  - About 350 MB of memory (RSS).
  - Ctrl+End and typing on the last line respond at once, because only the visible lines are shaped.
  - Files over 8 MB open without syntax highlighting.

## Screenshots

These were rendered by the real app under Xvfb with software Vulkan (llvmpipe):

- `screens/editor-dark.png`: explorer, tab, Rust highlighting, gutter, status bar
- `screens/command-palette.png`: fuzzy-filtered command palette
- `screens/multi-cursor-light.png`: light theme, three carets after Ctrl+D ×3 and typing
- `screens/find-replace.png`: find/replace bar with match count and highlighted matches
- `screens/large-file-1M-lines.png`: end of a 1,000,000-line file
