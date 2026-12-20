# TextMason Extensions

Extensions add commands, languages, snippets, colour themes, settings, status bar items and editor
features (completion, hover, formatting) to TextMason.

- **Declarative extensions** contain only JSON (languages, grammars, snippets, themes, commands, keys, settings). TextMason reads them itself and **runs no extension code**.
- **Code extensions** also have a `main` JavaScript file. It runs in the **extension host**, a separate Node.js process (an Electron `utilityProcess`). Extension code never runs in the TextMason window (renderer) or in the main process.

Install extensions from the **Marketplace** tab, from a folder, or from a `.zip` file you already have. The
marketplace has no server: it is a JSON index in a GitHub repository (see [Marketplace](#marketplace)).
Install only extensions you trust (see [Permissions and what is enforced](#permissions-and-what-is-enforced)).

Three complete samples live in [`docs/examples/extensions`](examples/extensions):

| Sample | Shows |
|---|---|
| `word-count-plus` | code extension: a command, a status bar item, a completion provider, settings, a context-menu entry and a key |
| `toml-language` | declarative: a TOML language with a Monarch grammar, comment and bracket rules and snippets |
| `token-minimizer` | a larger code extension: a bundled library loaded with `require('./core.js')`, five commands, the `clipboard` permission, edits over several selections, a quick pick, a message button that runs `edit.undo`, and a status bar item that follows the active document. It shrinks code, logs and prompts before you paste them into an AI assistant |

## Installing and managing extensions

Open the **Extensions** view (puzzle icon in the activity bar, or *Extensions: Show Extensions* in the Command Palette).

| Action | Where |
|---|---|
| Browse and install from the marketplace | **Marketplace** tab, or the commands `extensions.marketplace` / `extensions.marketplaceInstall` |
| Update to a newer marketplace version | *update x.y.z* badge → details → **Update**, or **Update** on the marketplace card |
| Install from a folder | **Install from Folder…** button, or the command `extensions.installFromFolder` |
| Install from a `.zip` | **Install from .zip…** button, or the command `extensions.installFromZip` |
| Details (contributions, permissions, activation state, errors) | click an extension in the list |
| Enable / disable | details → **Enable** / **Disable**, or `extensions.enable` / `extensions.disable` |
| Uninstall | details → **Uninstall**, or `extensions.uninstall` |
| Reload all extensions (restarts the extension host) | ↻ in the view title, or `extensions.reload` |
| Logs and errors | panel tab **Extension Output**, channel **Extensions** (`extensions.showOutput`) |
| Use a contributed colour theme | `extensions.colorTheme` |

The install, uninstall, enable and disable commands also accept an argument, which is useful for scripting
and tests: `registry.run('extensions.installFromFolder', 'C:\\path\\to\\my-ext')` or `{ path }`; and
`registry.run('extensions.disable', 'publisher.name')`.

Before anything is installed, TextMason copies the folder or unpacks the `.zip` into a private staging
folder, validates that copy and shows a confirmation that lists the extension's declared permissions and says
whether it runs code. What gets installed is exactly that staged copy: changing the source folder after the
confirmation has no effect. Extensions that ask for `process.spawn` or `network` must also be confirmed in a
native system dialog shown by the main process, so the TextMason window alone cannot approve them.

Installed extensions live in `<userData>/extensions/<publisher>.<name>-<version>` (on Windows
`%APPDATA%\TextMason\extensions`). Enabled/disabled state and the permissions granted at install time are
stored in `<userData>/extensions/extensions.json`. Installing another version of the same extension
replaces the old folder.

**`.zip` rules.** The archive may contain the extension at its root or inside a single top-level folder.
Only *stored* and *deflate* entries are accepted. TextMason refuses the whole archive if any entry:
- has an absolute path, a drive letter, a `..` segment, or a control character;
- contains `< > : " | ? *` (`:` also rules out NTFS alternate data streams such as `file:stream`);
- has a name part that ends with a dot or a space, or is a Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, with or without an extension, e.g. `aux.txt`);
- clashes with another entry when case and Unicode normalisation (NFC/NFD) are ignored, or is both a file and a folder (`a` and `a/b`);
- is a symbolic link or encrypted;

or if the archive (or its expanded content) is larger than 100 MB. ZIP64 archives are not supported.
Folders that contain symbolic links are refused too.

## Marketplace

The catalog is one `index.json` file (default
`https://raw.githubusercontent.com/niranjanvaramballi/textmason-extensions/main/index.json`, setting
`extensions.marketplaceUrl`). TextMason caches it for an hour in `<userData>/marketplace-cache.json` and uses
the cached copy when it is offline. A marketplace install downloads the entry's `.zip` over HTTPS only, checks
its size and SHA-256 against the index before unpacking it, and then goes through the same staging, zip rules,
validation and confirmations as **Install from .zip…**. The package must have the same id and version as its
index entry. Installed extensions with a lower version than the index are marked as having an update.

The index format, how to publish an extension (a pull request to the index repository) and the packaging
script `scripts/marketplace-entry.mjs` are described in [`marketplace/README.md`](marketplace/README.md).
The marketplace is part of the Rust (Tauri) build; the older Electron back end does not have these channels.

## Package layout

```
my-extension/
  package.json          manifest (required)
  extension.js          code, if "main" is set (CommonJS .js/.cjs or ES module .mjs)
  syntaxes/…            grammars
  snippets/…            snippet files
  themes/…              colour themes
```

## Manifest (`package.json`)

| Field | Required | Meaning |
|---|---|---|
| `name` | yes | lower-case letters, digits and `-` |
| `publisher` | yes | same rules as `name`. The extension id is `publisher.name` |
| `version` | yes | semantic version, e.g. `1.0.0` |
| `displayName` | no | name shown in the UI (defaults to `name`) |
| `description` | no | one sentence |
| `main` | no | relative path of the code entry point. Without it the extension is declarative |
| `engines.textmason` | yes | version range the extension works with, e.g. `^0.1.0`. Installation is refused if the running TextMason does not satisfy it. Supported: `^ ~ >= > <= < =`, `1.x`, `*`, space-separated AND, `\|\|` OR |
| `activationEvents` | no | when to start the code (see below). Ignored without `main` |
| `permissions` | no | any of `workspace.read`, `workspace.write`, `process.spawn`, `network`, `clipboard` |
| `contributes` | no | contribution points (see below) |

JSON files may contain `//` and `/* */` comments.

### Activation events

| Event | Activates when |
|---|---|
| `onStartup` | TextMason has started |
| `onCommand:<id>` | the command runs. Added automatically for every command in `contributes.commands` |
| `onLanguage:<languageId>` | a document with that language is opened or shown, or a document's language changes |
| `workspaceContains:<glob>` | a folder is opened that contains a matching file, e.g. `workspaceContains:**/Cargo.toml` (globs are relative to the folder; `node_modules` and `.git` are skipped; at most 20 000 files and 8 levels are scanned) |

An extension is activated once per host session. If `activate()` throws or does not finish within 10
seconds, the extension is marked **failed** and the error is written to the **Extensions** output channel.
Other extensions are not affected.

### Contribution points

```jsonc
"contributes": {
  "commands": [{ "id": "myext.sayHello", "title": "Say Hello", "category": "My Extension" }],
  "menus": {
    "editor/context": [{ "command": "myext.sayHello", "group": "myext" }],   // editor right-click menu
    "commandPalette": [{ "command": "myext.internal", "hidden": true }]      // hide from the palette
  },
  "keybindings": [{ "command": "myext.sayHello", "key": "Ctrl+K Y", "mac": "Cmd+K Y" }],
  "languages": [{ "id": "toml", "extensions": [".toml"], "filenames": ["Cargo.lock"], "aliases": ["TOML"], "configuration": "language-configuration.json" }],
  "grammars": [{ "language": "toml", "format": "monarch", "path": "syntaxes/toml.monarch.json" }],
  "snippets": [{ "language": "toml", "path": "snippets/toml.json" }],
  "themes": [{ "id": "my-dusk", "label": "Dusk", "path": "themes/dusk.json" }],
  "settings": [{ "key": "myext.greeting", "type": "string", "default": "Hello", "description": "What to say." }]
}
```

- **commands** — `id` must be dotted (`publisher.action`) and must not clash with a TextMason command. Contributed commands appear in the Command Palette as *Category: Title* and can be bound to keys like any other command.
- **menus** — `editor/context` adds an entry to the editor context menu; `commandPalette` with `"hidden": true` keeps a command out of the palette. Menu entries must refer to commands declared in `commands`.
- **keybindings** — key syntax as in `keybindings.json` (`Ctrl`, `Shift`, `Alt`, chords separated by a space; `Ctrl` means ⌘ on macOS unless you give `mac`). Built-in and user keybindings win; a clash is reported in the Extensions channel.
- **languages** — registers a language id with file extensions, file names and display aliases. `configuration` points to a language configuration file: `comments` (`lineComment`, `blockComment`), `brackets`, `autoClosingPairs`, `surroundingPairs` (pairs may be `["(", ")"]` or `{ "open", "close" }`), `wordPattern` and `indentationRules` (regular expressions as strings).
- **grammars** — syntax colouring for a language, in one of two formats:
  - `"format": "monarch"` — a [Monarch](https://microsoft.github.io/monaco-editor/monarch.html) tokenizer as JSON (regular expressions as strings). See `toml-language/syntaxes/toml.monarch.json`.
  - `"format": "udl"` — a TextMason User Defined Language definition (the same format as *Language → Define Your Language*, documented in `src/core/udl.mjs`): keywords, comments, strings, numbers, operators and keyword folding. If the language has no `configuration`, comment and bracket rules come from the UDL definition.
- **snippets** — a JSON object `{ "Name": { "prefix", "body", "description" } }` or an array of `{ prefix, body, description }`. `body` is a string or an array of lines; use `$1`, `${1:default}` and `$0` for tab stops.
- **themes** — a Monaco theme: `{ "base": "vs-dark" | "vs" | "hc-black" | "hc-light", "inherit": true, "rules": [{ "token": "keyword", "foreground": "ff8800" }], "colors": { "editor.background": "#101010" } }`. Choose it with *Extensions: Color Theme from Extension…*; it is stored in the normal `workbench.theme` setting. The theme colours the editor; the rest of the window keeps the TextMason dark palette.
- **settings** — `type` is `string`, `number`, `boolean`, `array` or `object`; `default` must match the type. Users change values in `settings.json`; extensions read them with `workspace.getConfiguration`.

When two enabled extensions contribute the same command id, key, theme id, setting key or a grammar for the
same language, the one whose id sorts first wins and the conflict is reported in the
Extensions channel. Languages with the same id are merged.

## Writing code: the `textmason` API

The API object is available in two ways (they are the same object):

```js
// CommonJS
const textmason = require('textmason');
exports.activate = function activate(api) { /* api === textmason */ };
exports.deactivate = function deactivate() { /* optional cleanup */ };
```

```js
// ES module (main: "extension.mjs")
import textmason, { window, commands } from 'textmason';
export function activate(api) {}
```

`activate(api)` may return a promise. `deactivate()` is called when the extension is disabled,
uninstalled, reloaded or when TextMason quits (2 seconds at most). Everything an extension registers
(commands, providers, listeners, status bar items, output channels) is disposed automatically after
`deactivate()`.

**Positions and ranges** use the editor's convention: 1-based `{ lineNumber, column }` and
`{ startLineNumber, startColumn, endLineNumber, endColumn }`.

### `commands`
| Member | Description |
|---|---|
| `registerCommand(id, fn)` → `Disposable` | `fn(...args)` may be async; its return value goes back to the caller. Ids not declared in the manifest work, but have no palette entry. An id that another extension declares is refused |
| `executeCommand(id, ...args)` → `Promise` | runs the extension's **own** commands (registered or declared in its manifest) and the TextMason commands in the allow-list below; anything else (other extensions' commands, `tools.run1`, file and settings commands, …) is refused. The first argument is passed to TextMason commands |

**Allowed TextMason commands** (they change only the open document or the view): `edit.undo`, `edit.redo`,
`edit.selectAll`, `actions.find`, `nav.gotoLine`, `editor.action.commentLine`, `editor.action.blockComment`,
`editor.action.formatDocument`, `editor.action.triggerSuggest`, `editor.action.indentLines`,
`editor.action.outdentLines`, `text.upper`, `text.lower`, `text.title`, `text.sortAsc`, `text.sortDesc`,
`text.trimTrailing`, `workbench.commandPalette`, `view.explorer`, `view.search`, `view.outline`,
`view.extensions`. The same rule applies to a status bar item's `command`: any other command is removed from
the item (and logged).

### `window`
| Member | Description |
|---|---|
| `showInformationMessage(msg, ...items)`, `showWarningMessage`, `showErrorMessage` → `Promise<string \| null>` | notification; with `items` it shows buttons and resolves to the chosen one (or `null` after dismissal / 30 s). Without items it resolves at once |
| `showQuickPick(items, { placeHolder })` → `Promise<item \| undefined>` | `items` are strings or `{ label, description, detail }` (or a promise of them) |
| `showInputBox({ prompt, value, placeHolder })` → `Promise<string \| undefined>` | |
| `createOutputChannel(name)` → `{ name, append, appendLine, clear, show, dispose }` | appears in the **Extension Output** panel tab |
| `createStatusBarItem(alignment = 'right', priority = 0)` → `{ text, tooltip, command, show(), hide(), dispose() }` | clicking runs `command` |

### `workspace`
| Member | Description |
|---|---|
| `rootPath` | open folder or `null` |
| `textDocuments` | documents open in the editor (see *Document* below) |
| `openTextDocument(path)` → `Promise<Document>` | an open document, or the file read from disk (needs `workspace.read`; files must be inside the workspace folder; `languageId` is `plaintext` for files not open in an editor) |
| `onDidOpenTextDocument(fn)`, `onDidChangeTextDocument(fn)`, `onDidSaveTextDocument(fn)`, `onDidCloseTextDocument(fn)` → `Disposable` | change events are debounced (about 250 ms) |
| `getConfiguration(section)` → `{ get(key, default), has(key) }` | reads `section.key` from the user's settings, falling back to contributed defaults |
| `fs.readFile(path)` → `Promise<string>` | UTF-8 text, path relative to or inside the workspace folder. Needs `workspace.read` |
| `fs.writeFile(path, text)` → `Promise<true>` | creates folders as needed. Needs `workspace.write` |

### `editor`
| Member | Description |
|---|---|
| `activeDocument` | the document in the focused editor, or `undefined` |
| `selections` | ranges of the active editor's selections |
| `onDidChangeActiveDocument(fn)` → `Disposable` | `fn(document \| undefined)` |
| `edit([{ range, text }])` → `Promise<true>` | edits the active document as one undo step |
| `insertSnippet(snippet, range?)` → `Promise<true>` | inserts a snippet (`$1`, `$0` …) at the selection or `range` |

### `languages`
Providers are called from the editor through IPC with a timeout (completion and hover 1.5 s, formatting
3 s). A provider that throws or times out returns nothing; the error is logged.

| Member | Provider method | Return |
|---|---|---|
| `registerCompletionItemProvider(languages, provider, ...triggerChars)` | `provideCompletionItems(document, position)` | array (or `{ items }`) of strings or `{ label, kind, detail, documentation, insertText, snippet, sortText }`. `kind` is a Monaco completion kind name such as `'text'`, `'function'`, `'keyword'`; `snippet: true` treats `insertText` as a snippet |
| `registerHoverProvider(languages, provider)` | `provideHover(document, position)` | `{ contents: string \| string[] (Markdown), range? }` or `null` |
| `registerDocumentFormattingEditProvider(languages, provider)` | `provideDocumentFormattingEdits(document, { tabSize, insertSpaces })` | `[{ range, text }]` |

`languages` is a language id, `{ language }`, or an array of them.

### `env` and `extension`
| Member | Description |
|---|---|
| `env.clipboard.readText()`, `env.clipboard.writeText(text)` | needs `clipboard` |
| `extension.id`, `extension.path`, `extension.permissions` | about the calling extension |
| `extension.readFile(relativePath)` → `Promise<string>` | reads one of the extension's own files (UTF-8). Needs no permission; links that lead outside the extension folder are refused |

### Document
`{ uri, path, languageId, version, lineCount, getText(range?) }`. Documents are snapshots: read
`editor.activeDocument` again after awaiting. Documents larger than 5 MB are mirrored without text.

## Permissions and what is enforced

Code extensions are Node.js programs, and **TextMason cannot sandbox them**. All extensions run in one
extension host process with full access to your user account as far as the operating system is concerned.
The guards below make honest extensions declare what they do, show that to you before installing, and stop
**accidents and casual misuse**. They are best-effort checks inside the same process as the extension code,
**not a security boundary against a malicious extension**. Install only extensions you trust.

### Checked by the main process (the strongest checks)
| What | Rule |
|---|---|
| `workspace.fs.readFile`, `openTextDocument` (files not open in an editor) | need `workspace.read`; the path must be inside the open workspace folder **after following symbolic links** (the deepest existing part of the path is resolved with `realpath`) |
| `workspace.fs.writeFile` | needs `workspace.write`; same containment rule, also for folders it creates |
| `env.clipboard.*` | needs `clipboard` |
| `executeCommand` of TextMason commands, status bar item commands | only the allow-list above and the extension's own commands |
| Registering a command that another extension declares | refused |
| Messages from the host | carry a per-host secret that main sends before any extension code loads; messages without it (for example sent by extension code through `process.parentPort` while pretending to be another extension) are ignored and logged |
| Installing an extension that asks for `process.spawn` or `network` | native confirmation dialog shown by main |

### Checked inside the extension host (best effort)
For code whose call stack starts in an extension's folder:

| Permission | Unlocks |
|---|---|
| *(none)* | built-in modules not listed below, `textmason`, and files **inside the extension's own folder**. Loading files from anywhere else (including TextMason's own code) is refused, as are `import()`s of `data:`, `http:` and other non-`file:` URLs |
| `workspace.read` or `workspace.write` | the `fs` and `fs/promises` modules. Once loaded, `fs` is **not** limited to the workspace: the containment rule above applies only to the `workspace.fs` API. Extensions without these permissions read their own files with `extension.readFile` |
| `network` | `net`, `tls`, `http`, `https`, `http2`, `dgram`, `dns`; and `fetch`, `WebSocket`, `EventSource` |
| `process.spawn` | `child_process`, `worker_threads`, `cluster`, and the modules that can switch the guards off or run code outside the extension's files: `module`, `vm`, `v8`, `inspector`, `wasi`, `repl`, `trace_events`; signalling *other* processes with `process.kill` |

The checks cover `require`, `import`, `import()`, `process.getBuiltinModule`, `module.createRequire` and
calls to `Module._load` with a forged parent. These are refused for every extension, whatever its permissions:
`process.binding`, `process._linkedBinding`, `process.dlopen` (so native add-ons cannot be loaded),
`process.reallyExit`, `process.abort`, `process.exit`, `module.registerHooks`, `module.register`, and
`process.kill` aimed at the extension host, TextMason or a process group. The guard functions, `Module._load`,
`Module._resolveFilename`, `Error.stackTraceLimit` and `Error.prepareStackTrace` are locked so that they cannot
be replaced, and an extension cannot obtain another extension's API object.

### Known ways around the host checks
A determined extension can still get past the in-process checks, for example by:
- **Losing the call stack.** Attribution relies on the extension's files appearing in the JavaScript call stack. A guarded function handed to a timer or event as a bound function (no extension frame on the stack), or code in a dependency loaded before the guards, is not attributed to the extension.
- **Interfering with shared objects.** All extensions and the host share one JavaScript realm: an extension can patch built-in prototypes (`Promise`, `Array`, `JSON` …) or Node objects the host uses, and so observe or change other extensions and the host itself.
- **Using a permission for more than it says.** `workspace.read`/`workspace.write` give the whole `fs` module, and with it every file your account can reach; `process.spawn` gives full access to Node.js and the operating system.
- **Exhausting resources.** An endless loop freezes the host (and with it every extension) until TextMason restarts it or quits; memory exhaustion crashes it.
- **Racing the file system.** Workspace paths are resolved before the read or write; a link swapped in between can still redirect it.

### Why not the Node.js permission model?
We tested whether Electron 45's `utilityProcess` honours Node's permission flags
(`execArgv: ['--permission', '--allow-fs-read=…']`, and `--experimental-permission`). It does not: the flags
appear in `process.execArgv` but are not applied (`process.permission` is undefined, and file, child-process
and worker access stay unrestricted; other Node/V8 flags such as `--expose-gc` are ignored too). Running the
host as a plain `node` child is not an option in release builds, because the `RunAsNode` fuse is off. File
system and process restrictions are therefore **not** enforced by the operating system. If a future Electron
applies these flags, the host can be started with `--permission --allow-fs-read=<extension folder>[,<workspace>]`
(plus `--allow-child-process` only when `process.spawn` is declared) without API changes.

## Reliability

- Each extension's `activate`, commands, providers and event listeners run in `try/catch`; one extension's
  errors never stop another. Uncaught errors and unhandled rejections in the host are attributed to the
  extension in whose files they started and logged to the **Extensions** channel.
- If the extension host process dies, TextMason logs it, removes the host's status bar items, commands and
  providers, and restarts it after 1 s, 2 s, 4 s … (at most 30 s; the delay resets after a minute without
  crashes). Activation events that already fired are replayed, so extensions come back by themselves.
- An extension that was activating when the host died is marked **crashed** and is not started again until
  you disable and re-enable it (or reload extensions).
- Declarative contributions do not depend on the host: languages, grammars, snippets and themes keep working
  even if code extensions fail.

## Limits

- A language id registered by an extension stays known to the editor until TextMason restarts, even after
  uninstalling; its grammar, configuration and snippets are removed immediately.
- Grammars must be Monarch JSON or UDL; TextMate grammars are not supported.
- Only the editor context menu and the Command Palette accept menu contributions.
- Extensions cannot change `Error.prepareStackTrace` or `Error.stackTraceLimit` (the guards depend on them), so libraries such as `source-map-support` have no effect, and native add-ons (`.node` files) cannot be loaded.
- The host sees open documents through a mirror updated about every 250 ms.

## Developing an extension

1. Copy `docs/examples/extensions/word-count-plus` and change `name`, `publisher` and the command ids.
2. Install it with **Install from Folder…**. TextMason runs the installed copy, so after changing your source
   install it again (it replaces the previous copy). *Extensions: Reload Extensions* restarts the extension host.
3. Watch the **Extension Output** panel tab (channel **Extensions**) for activation messages and errors.
4. Package it as a `.zip` of the folder to share it, or publish it to the marketplace with
   `scripts/marketplace-entry.mjs` (see [`marketplace/README.md`](marketplace/README.md)).
