// Language Server Protocol helpers shared by the main process (framing, URIs, server presets, client
// capabilities) and the renderer (positions, edits, markdown, kind tables). Pure: no Node or DOM APIs.

const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** JSON-RPC message → bytes with a Content-Length header (the length counts UTF-8 bytes, not characters). */
export function encodeMessage(msg) {
  const body = encoder.encode(JSON.stringify(msg));
  const head = encoder.encode(`Content-Length: ${body.length}\r\n\r\n`);
  const out = new Uint8Array(head.length + body.length);
  out.set(head); out.set(body, head.length);
  return out;
}

const CRLFCRLF = [13, 10, 13, 10];
function headerEnd(buf) {
  outer: for (let i = 0; i + 3 < buf.length; i++) { for (let k = 0; k < 4; k++) if (buf[i + k] !== CRLFCRLF[k]) continue outer; return i; }
  return -1;
}

export const MAX_MESSAGE_BYTES = 256 * 1024 * 1024;
/**
 * Incremental decoder for a Content-Length framed stream. Chunks may split or join messages anywhere.
 * Never throws: bad frames, bad JSON and errors from onMessage go to onError. A message over `maxBytes`
 * is a fatal error (error.fatal) and the reader stops.
 */
export class MessageReader {
  constructor(onMessage, onError = () => {}, maxBytes = MAX_MESSAGE_BYTES) { Object.assign(this, { onMessage, onError, maxBytes, chunks: [], size: 0, need: -1, dead: false }); }
  feed(chunk) {
    if (this.dead) return;
    this.chunks.push(chunk); this.size += chunk.length;
    while (this.size >= this.need) {
      const buf = this.take();
      const end = headerEnd(buf);
      if (end < 0) { this.keep(buf); this.need = this.size + 1; return; }
      const m = /content-length:\s*(\d+)/i.exec(decoder.decode(buf.subarray(0, end)));
      if (!m) { this.onError(new Error('LSP message header without Content-Length')); this.keep(buf.subarray(end + 4)); this.need = -1; continue; }
      if (Number(m[1]) > this.maxBytes) { this.dead = true; this.keep(new Uint8Array(0)); this.onError(Object.assign(new Error(`LSP message of ${m[1]} bytes exceeds the ${this.maxBytes}-byte limit`), { fatal: true })); return; }
      const total = end + 4 + Number(m[1]);
      if (buf.length < total) { this.keep(buf); this.need = total; return; }
      const body = decoder.decode(buf.subarray(end + 4, total));
      this.keep(buf.subarray(total)); this.need = -1;
      try {
        const msg = JSON.parse(body);
        if (msg && typeof msg === 'object' && !Array.isArray(msg)) this.onMessage(msg); else this.onError(new Error('LSP message is not an object'));
      } catch (e) { this.onError(e); }
    }
  }
  take() {
    if (this.chunks.length === 1) return this.chunks[0];
    const buf = new Uint8Array(this.size); let o = 0;
    for (const c of this.chunks) { buf.set(c, o); o += c.length; }
    return buf;
  }
  keep(buf) { this.chunks = buf.length ? [buf] : []; this.size = buf.length; }
}

// ---- URIs
export function pathToUri(p) {
  let s = String(p).replace(/\\/g, '/');
  let authority = '';
  if (s.startsWith('//')) { const i = s.indexOf('/', 2); authority = i < 0 ? s.slice(2) : s.slice(2, i); s = i < 0 ? '/' : s.slice(i); }
  else if (/^[A-Za-z]:/.test(s)) s = '/' + s;
  const encoded = s.split('/').map((seg, i) => (i === 1 && /^[A-Za-z]:$/.test(seg) ? seg : encodeURIComponent(seg))).join('/');
  return `file://${authority}${encoded}`;
}
/** File path of a file: URI, or null for other schemes and malformed URIs. */
export function uriToPath(uri, platform) {
  if (typeof uri !== 'string' || !/^file:/i.test(uri)) return null;
  let u, p;
  try { u = new URL(uri); p = decodeURIComponent(u.pathname); } catch { return null; }
  if (u.host) p = `//${u.host}${p}`;
  if (platform !== 'win32') return p;
  if (/^\/[A-Za-z]:/.test(p)) p = p.slice(1);
  return p.replace(/\//g, '\\');
}

// ---- Positions. LSP and Monaco both count UTF-16 code units; LSP is 0-based, Monaco 1-based.
export const toLspPosition = (p) => ({ line: p.lineNumber - 1, character: p.column - 1 });
export const toLspRange = (r) => ({ start: { line: r.startLineNumber - 1, character: r.startColumn - 1 }, end: { line: r.endLineNumber - 1, character: r.endColumn - 1 } });
export const fromLspRange = (r) => ({ startLineNumber: r.start.line + 1, startColumn: r.start.character + 1, endLineNumber: r.end.line + 1, endColumn: r.end.character + 1 });

function lineStarts(text) {
  const starts = [0];
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c === 13 && text.charCodeAt(i + 1) === 10) i++;
    if (c === 13 || c === 10) starts.push(i + 1);
  }
  return starts;
}
function lineEnd(text, starts, line) {
  let end = line + 1 < starts.length ? starts[line + 1] : text.length;
  if (end > starts[line] && text.charCodeAt(end - 1) === 10) end--;
  if (end > starts[line] && text.charCodeAt(end - 1) === 13) end--;
  return end;
}
/** Text offset of an LSP position; out-of-range lines/characters clamp to the document/line end as the spec asks. */
export function offsetAt(text, pos, starts = lineStarts(text)) {
  if (pos.line >= starts.length) return text.length;
  if (pos.line < 0) return 0;
  return Math.min(starts[pos.line] + Math.max(0, pos.character), lineEnd(text, starts, pos.line));
}
export function positionAt(text, offset, starts = lineStarts(text)) {
  const o = Math.max(0, Math.min(offset, text.length));
  let lo = 0, hi = starts.length - 1;
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (starts[mid] <= o) lo = mid; else hi = mid - 1; }
  return { line: lo, character: o - starts[lo] };
}

/** Apply LSP TextEdits (all relative to the original text). Edits at the same position keep their array order. */
export function applyTextEdits(text, edits) {
  const starts = lineStarts(text);
  const spans = edits.map((e, i) => ({ s: offsetAt(text, e.range.start, starts), e: offsetAt(text, e.range.end, starts), t: e.newText, i }));
  spans.sort((a, b) => a.s - b.s || a.e - b.e || a.i - b.i);
  for (let k = 1; k < spans.length; k++) if (spans[k].s < spans[k - 1].e) throw new Error('Overlapping text edits');
  let out = ''; let at = 0;
  for (const sp of spans) { out += text.slice(at, sp.s) + sp.t; at = sp.e; }
  return out + text.slice(at);
}
/** didChange content changes are applied one after another; a change without a range replaces everything. */
export const applyContentChanges = (text, changes) => changes.reduce((t, c) => (c.range ? applyTextEdits(t, [{ range: c.range, newText: c.text }]) : c.text), text);

/** WorkspaceEdit (changes and/or documentChanges) → [{ uri, edits }]. Resource operations are not advertised. */
export function workspaceEditEntries(edit) {
  const byUri = new Map();
  const add = (uri, edits) => { if (!byUri.has(uri)) byUri.set(uri, []); byUri.get(uri).push(...edits); };
  for (const [uri, edits] of Object.entries(edit?.changes || {})) add(uri, edits);
  for (const dc of edit?.documentChanges || []) if (dc.textDocument) add(dc.textDocument.uri, dc.edits);
  return [...byUri].map(([uri, edits]) => ({ uri, edits }));
}

// ---- Presentation
const escapeMd = (s) => s.replace(/[\\`*_{}[\]()#+\-.!|<>]/g, '\\$&');
/** Hover / documentation contents (MarkupContent, MarkedString or arrays of them) → markdown strings. */
export function toMarkdown(contents) {
  if (contents == null || contents === '') return [];
  if (Array.isArray(contents)) return contents.flatMap(toMarkdown);
  if (typeof contents === 'string') return [contents];
  if ('kind' in contents) return contents.value ? [contents.kind === 'markdown' ? contents.value : escapeMd(contents.value)] : [];
  const fence = '`'.repeat(Math.max(3, ...(String(contents.value).match(/`+/g) || []).map((r) => r.length + 1)));
  return [`${fence}${contents.language || ''}\n${contents.value}\n${fence}`];
}
export const COMPLETION_KINDS = ['Text', 'Method', 'Function', 'Constructor', 'Field', 'Variable', 'Class', 'Interface', 'Module', 'Property', 'Unit', 'Value', 'Enum', 'Keyword', 'Snippet', 'Color', 'File', 'Reference', 'Folder', 'EnumMember', 'Constant', 'Struct', 'Event', 'Operator', 'TypeParameter'];
export const SYMBOL_KINDS = ['File', 'Module', 'Namespace', 'Package', 'Class', 'Method', 'Property', 'Field', 'Constructor', 'Enum', 'Interface', 'Function', 'Variable', 'Constant', 'String', 'Number', 'Boolean', 'Array', 'Object', 'Key', 'Null', 'EnumMember', 'Struct', 'Event', 'Operator', 'TypeParameter'];
/** LSP DiagnosticSeverity (1 error … 4 hint) → Monaco MarkerSeverity (8, 4, 2, 1). */
export const markerSeverity = (s) => [8, 8, 4, 2, 1][s] || 8;
export const SEVERITY_NAMES = ['', 'error', 'warning', 'info', 'hint'];

/** Hierarchical DocumentSymbol[] or flat SymbolInformation[] → [{ name, kind, line, column, depth }] in document order. */
export function flattenSymbols(list, depth = 0, out = []) {
  for (const s of list || []) {
    const r = s.selectionRange || s.range || s.location.range;
    out.push({ name: s.name, kind: SYMBOL_KINDS[s.kind - 1] || 'Symbol', line: r.start.line + 1, column: r.start.character + 1, depth, detail: s.detail || s.containerName || '' });
    if (s.children) flattenSymbols(s.children, depth + 1, out);
  }
  if (depth === 0) out.sort((a, b) => a.line - b.line || a.column - b.column);
  return out;
}

// ---- Servers
/** Monaco language id (+ file name) → LSP languageId. */
export function lspLanguageId(monacoId, file = '') {
  const ext = /\.([^.\\/]+)$/.exec(file)?.[1]?.toLowerCase();
  if (monacoId === 'typescript' && ext === 'tsx') return 'typescriptreact';
  if (monacoId === 'javascript' && ext === 'jsx') return 'javascriptreact';
  return { shell: 'shellscript' }[monacoId] || monacoId;
}

export const PRESETS = {
  typescript: { command: 'typescript-language-server', args: ['--stdio'], languages: ['typescript', 'javascript'], rootPatterns: ['tsconfig.json', 'jsconfig.json', 'package.json', '.git'] },
  tsgo: { command: 'tsc', args: ['--lsp', '--stdio'], languages: ['typescript', 'javascript'], rootPatterns: ['tsconfig.json', 'jsconfig.json', 'package.json', '.git'] }, // TypeScript 7 (native)
  python: { command: 'pyright-langserver', args: ['--stdio'], languages: ['python'], rootPatterns: ['pyrightconfig.json', 'pyproject.toml', 'setup.py', 'setup.cfg', 'requirements.txt', '.git'] },
  java: { command: 'jdtls', args: [], languages: ['java'], rootPatterns: ['pom.xml', 'build.gradle', 'build.gradle.kts', 'settings.gradle', '.git'] },
  clangd: { command: 'clangd', args: [], languages: ['c', 'cpp'], rootPatterns: ['compile_commands.json', 'compile_flags.txt', '.clangd', '.git'] },
  go: { command: 'gopls', args: [], languages: ['go'], rootPatterns: ['go.work', 'go.mod', '.git'] },
  rust: { command: 'rust-analyzer', args: [], languages: ['rust'], rootPatterns: ['Cargo.toml', '.git'] },
  json: { command: 'vscode-json-language-server', args: ['--stdio'], languages: ['json'], rootPatterns: ['.git'], initializationOptions: { provideFormatter: true } },
  html: { command: 'vscode-html-language-server', args: ['--stdio'], languages: ['html'], rootPatterns: ['.git'], initializationOptions: { provideFormatter: true } },
  css: { command: 'vscode-css-language-server', args: ['--stdio'], languages: ['css', 'scss', 'less'], rootPatterns: ['.git'], initializationOptions: { provideFormatter: true } },
  yaml: { command: 'yaml-language-server', args: ['--stdio'], languages: ['yaml'], rootPatterns: ['.git'] },
  bash: { command: 'bash-language-server', args: ['start'], languages: ['shell'], rootPatterns: ['.git'] },
  php: { command: 'intelephense', args: ['--stdio'], languages: ['php'], rootPatterns: ['composer.json', '.git'] },
  lua: { command: 'lua-language-server', args: [], languages: ['lua'], rootPatterns: ['.luarc.json', '.luarc.jsonc', '.git'] },
};

/** Presets merged with the `lsp.servers` setting (same id overrides fields; `enabled: false` removes). User servers come first. */
export function serverConfigs(user = {}) {
  const ids = [...Object.keys(user || {}), ...Object.keys(PRESETS).filter((id) => !(id in (user || {})))];
  const out = [];
  for (const id of ids) {
    const c = { args: [], languages: [], rootPatterns: ['.git'], ...PRESETS[id], ...(user?.[id] || {}), id };
    if (c.enabled === false || typeof c.command !== 'string' || !c.command) continue;
    out.push(c);
  }
  return out;
}

const range = (n) => Array.from({ length: n }, (_, i) => i + 1);
export const CLIENT_CAPABILITIES = {
  general: { positionEncodings: ['utf-16'] },
  workspace: { diagnostics: { refreshSupport: true }, applyEdit: true, workspaceEdit: { documentChanges: true }, configuration: true, workspaceFolders: true, didChangeConfiguration: {}, executeCommand: {}, symbol: { symbolKind: { valueSet: range(26) } } },
  window: { workDoneProgress: true, showMessage: { messageActionItem: { additionalPropertiesSupport: false } } },
  textDocument: {
    synchronization: { didSave: true },
    completion: {
      contextSupport: true, completionItemKind: { valueSet: range(25) }, completionList: { itemDefaults: ['editRange', 'insertTextFormat', 'commitCharacters'] },
      completionItem: { snippetSupport: true, insertReplaceSupport: true, documentationFormat: ['markdown', 'plaintext'], deprecatedSupport: true, tagSupport: { valueSet: [1] }, preselectSupport: true, commitCharactersSupport: true, labelDetailsSupport: true, resolveSupport: { properties: ['documentation', 'detail', 'additionalTextEdits'] } },
    },
    hover: { contentFormat: ['markdown', 'plaintext'] },
    signatureHelp: { contextSupport: true, signatureInformation: { documentationFormat: ['markdown', 'plaintext'], activeParameterSupport: true, parameterInformation: { labelOffsetSupport: true } } },
    definition: { linkSupport: true }, declaration: { linkSupport: true }, typeDefinition: { linkSupport: true }, implementation: { linkSupport: true },
    references: {}, documentHighlight: {}, formatting: {}, rangeFormatting: {}, rename: { prepareSupport: true },
    documentSymbol: { hierarchicalDocumentSymbolSupport: true, symbolKind: { valueSet: range(26) } },
    codeAction: { isPreferredSupport: true, dataSupport: true, resolveSupport: { properties: ['edit'] }, codeActionLiteralSupport: { codeActionKind: { valueSet: ['', 'quickfix', 'refactor', 'refactor.extract', 'refactor.inline', 'refactor.rewrite', 'source', 'source.organizeImports'] } } },
    publishDiagnostics: { versionSupport: true, tagSupport: { valueSet: [1, 2] } }, diagnostic: {},
  },
};
