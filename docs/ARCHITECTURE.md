# TextMason architecture

| Part | Where | What it does |
|---|---|---|
| **App shell** | `src-tauri/` | Window, native menu, dialogs, clipboard, close and restore, preview pages. One command, `tm_invoke(channel, args)`, carries every request from the UI |
| **Routing** | `src-tauri/src/dispatch.rs` | Hands each channel to the crate that owns it |
| **Services** | `crates/tm-*` | `files`, `search` (also the Java index and large files), `git`, `trust`, `term`, `spell`, `lsp`, `dap`, `ext`, `ai`, `remote`. Each has a `handle` function and its own tests, and knows nothing about Tauri |
| **Shared interface** | `crates/tm-core` | The `Host` trait: send an event, find the user data folder, ask the user |
| **Current UI** | `src/renderer`, `src/core` | JavaScript on Monaco and xterm.js, shown in the system web view |
| **New UI** | `native/` | Rust on GPUI, in development. Calls the same crates directly |
| **Extension host** | `crates/tm-ext/host` | Runs extensions, which are JavaScript, in a separate Node.js process |

## A request
1. The UI calls `window.textmason.invoke('fs:read', path)`, defined in `src-tauri/src/bridge.js`.
2. `tm_invoke` offers it to the shell, then to `dispatch.rs`, which passes it to `tm-files`.
3. The result returns as JSON. Progress and later news arrive as events through `window.textmason.on(...)`.

Requests run at the same time, so the UI queues calls whose order matters (terminal input, document changes) and keeps events that arrive before the answer to the request that caused them.

## Security
- The UI has no direct access to files or programs; it can only use the channels.
- A strict content security policy applies; previews load from a separate address that serves only the folder being previewed.
- Programs named by a workspace run only after the user trusts that folder.
- Passwords and API keys are kept in the system's password store, never in settings.
- Extensions run in their own process and each needs the user's approval for risky permissions. Node.js extensions are not sandboxed by the operating system; see [EXTENSIONS.md](EXTENSIONS.md).
- Release builds contain no test driver; CI checks the executable.
- The UI's own JavaScript is obfuscated in release builds (`scripts/protect.mjs`). This makes the code harder to read, not impossible; no secrets are kept in the app.
