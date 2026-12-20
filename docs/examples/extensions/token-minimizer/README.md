# Token Minimizer (sample extension)

Shrinks code, logs and prompts before you paste them into Claude, Copilot or another AI assistant. It removes
comments, extra indentation, blank lines, log timestamps, repeated lines and library stack frames. Text inside
string literals is never changed. It covers 32 language families.

| Feature | How |
|---|---|
| Copy the selection or file, minimized | `Ctrl+Alt+M`, or right-click → **Copy Minimized for AI** |
| Copy as a Markdown code block with the file name | right-click → **Copy Minimized as Markdown** |
| Minimize the file itself (one undo step) | right-click → **Minimize in Place** |
| Token count before and after | status bar; click it for a breakdown |
| Change preset (`code`, `logs`, `prompt`, `json`, `max`) | **Token Minimizer: Choose Preset…** until restart, or `"tokenMinimizer.preset"` in settings.json |

Permission: `clipboard` only.

What the sample shows: a code extension that bundles a library (`core.js`, loaded with `require('./core.js')`),
five commands, a status bar item that follows the active document, a quick pick, a message with a button that
runs an allowed built-in command (`edit.undo`), editor edits over several selections, clipboard access and
settings.

Tests: `test/token-minimizer-engine.test.mjs` (the engine, language by language) and
`test/integration/token-minimizer.test.mjs` (installed and run in the extension host, through both the
Electron and the Rust host code).
