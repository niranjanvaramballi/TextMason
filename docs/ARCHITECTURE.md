# TextMason architecture

One program, written in Rust. The window and the services run in the same process; there is no web view.

| Part | Where | What it does |
|---|---|---|
| **App** | `native/` | Editor, views, commands, menus and windows, on GPUI. Structure: [native/GPUI-NOTES.md](native/GPUI-NOTES.md) |
| **Services** | `crates/tm-*` | `files`, `search` (also the Java index and large files), `git`, `trust`, `term`, `spell`, `lsp`, `dap`, `ext`, `ai`, `remote`. Each has a `handle` function and its own tests, and knows nothing about the window |
| **Shared interface** | `crates/tm-core` | The `Host` trait: send an event, find the user data folder, ask the user |
| **Extension host** | `crates/tm-ext/host` | Runs extensions, which are JavaScript, in a separate Node.js process |
| **Installers** | `xtask/` | Builds, checks and publishes them |

## A request
1. The app calls a service by channel, such as `fs:read` with a path, without blocking the window.
2. `services::route` passes it to the crate that owns the channel, here `tm-files`.
3. The result returns as JSON. Progress and later news arrive as events through the `Host`.

Requests run at the same time, so the app queues calls whose order matters (terminal input, document changes).

## Security
- Programs named by a workspace run only after the user trusts that folder.
- Passwords and API keys are kept in the system's password store, never in settings.
- A second start hands its files to the running window over a channel that only the same user can use and that accepts nothing but paths.
- Extensions run in their own process and each needs the user's approval for risky permissions. Node.js extensions are not sandboxed by the operating system; see [EXTENSIONS.md](EXTENSIONS.md).
- Release builds are stripped and contain no test code and no paths of the build machine; CI checks the executable. This makes the program harder to take apart, not impossible; no secrets are kept in it.
