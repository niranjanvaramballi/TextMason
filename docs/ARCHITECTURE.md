# TextMason — Architecture

![TextMason architecture](architecture.svg)

## Processes
| Process | Code | Responsibilities | Trust |
|---|---|---|---|
| **Renderer** | `src/renderer`, `src/core` | Workbench UI, Monaco editor, documents and models, commands/keymap, features (search, bookmarks, macros, clips, tools UI, custom editors, Java navigation) | Untrusted by design: sandboxed, `contextIsolation`, no Node.js, strict CSP, served from `textmason://app` |
| **Preload bridge** | `src/preload/preload.cjs` | Exposes `window.textmason.invoke/on` for ~60 allow-listed channels and 12 events, plus `pathForFile` for drag & drop | The only platform surface the UI can reach (MOB-01: a mobile shell implements the same API) |
| **Main** | `src/main` | Windows, menus, protocols, IPC router with sender-frame validation, FileService (decode, safe save, chunking, watcher), Stores + HotExit, ToolService/TerminalService, app lifecycle | Full OS access |
| **Indexer** | `src/indexer` | Electron `utilityProcess`: Find in Files, Java symbol index (+ disk cache), Large File Viewer indexing and reads | Node.js, no UI; talks to main over `parentPort` |
| **Preview** | `textmason-preview://<token>/` | Sandboxed iframe that can read only the previewed document's folder | Separate origin, no bridge |

## Key flows
```mermaid
sequenceDiagram
  participant U as User
  participant R as Renderer (Monaco)
  participant P as Preload
  participant M as Main
  participant I as Indexer
  U->>R: Ctrl+Click on OrderService
  R->>P: invoke('java.resolve', {file, src, word, qualifier})
  P->>M: ipc (sender frame checked)
  M->>I: postMessage(java.resolve)
  I-->>M: candidates (file, line, column)
  M-->>R: result
  R->>R: create shadow model, Monaco opener → open tab at declaration
```

- **Open:** main reads bytes → detects encoding/EOL/binary → checks lossless round trip → text sent in ≤ 4 MB chunks → renderer creates one Monaco model per document (shared by split views).
- **Edit:** model changes → hot-exit journal written 1 s after typing pauses → dirty state → tab/status bar.
- **Save:** renderer sends text + encoding + EOL → main checks unrepresentable characters → backs up the old bytes → writes in place (retries if locked) → returns the new mtime so the watcher ignores our own save.
- **Search in files:** renderer → main → indexer streams batches → Results panel.
- **Close/exit:** main asks the renderer to flush journals and session, then closes. A crash loses at most ~1 s of typing.

## Security and code protection (release builds)
| Layer | Control |
|---|---|
| Renderer | sandbox, contextIsolation, no nodeIntegration, CSP without `unsafe-eval`, no webviews, `window.open`/navigation denied, permissions denied |
| IPC | allow-listed channels in preload; every main handler checks the sender is the `textmason://app` main frame; arguments validated |
| Protocols | `textmason://` serves only the app's own folders (path traversal refused); preview origin serves only one registered folder |
| Binary integrity | Electron Fuses: RunAsNode off, NODE_OPTIONS off, `--inspect` CLI off, cookie encryption on, **asar integrity validation on**, **load app only from asar** |
| Debugging | packaged builds disable DevTools, remove the DevTools menu item, close DevTools if opened, and exit when started with `--inspect*`, `--remote-debugging-*` or `--js-flags` |
| Test hooks | all `TEXTMASON_*` test entry points sit inside `@test-hooks` markers and are **stripped from release builds**; the build fails if any remain |
| Source protection | `scripts/protect.mjs` obfuscates and minifies all of TextMason's own JavaScript (identifier renaming, encoded string arrays, control-flow flattening, comments removed, no source maps) before packaging |

**Limits (be aware):** code that runs on a user's machine can always be analysed with enough effort. Obfuscation and the controls above make reading, modifying or re-using TextMason's code much harder; they cannot make it impossible. Keep secrets (API keys, licence-signing keys) out of the client entirely. Third-party components (Monaco, iconv-lite) ship unmodified with their licence notices, as their licences require.
