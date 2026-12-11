// Debug Adapter Protocol helpers shared by main and renderer: Content-Length framing, launch.json parsing,
// ${variable} substitution and the adapter presets (which program to start for each debug type).
import { stripJsonComments } from './jsonc.mjs';

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const HEADER_END = [13, 10, 13, 10];

export function encodeMessage(msg) {
  const body = encoder.encode(JSON.stringify(msg));
  const head = encoder.encode(`Content-Length: ${body.length}\r\n\r\n`);
  const out = new Uint8Array(head.length + body.length);
  out.set(head); out.set(body, head.length);
  return out;
}

function indexOfHeaderEnd(buf, limit) {
  outer: for (let i = 0; i + 3 < Math.min(buf.length, limit); i++) {
    for (let k = 0; k < 4; k++) if (buf[i + k] !== HEADER_END[k]) continue outer;
    return i;
  }
  return -1;
}
export const MAX_HEADER = 64 * 1024;
export const MAX_MESSAGE = 256 * 1024 * 1024;

/** Incremental reader: push() raw bytes, get back complete messages (objects only). Content-Length counts bytes.
 * Chunks are only joined once a whole message is there, so a large body arriving in many chunks costs linear time. */
export class MessageReader {
  constructor(onError = () => {}) { this.chunks = []; this.size = 0; this.need = null; this.onError = onError; }
  flat() {
    if (this.chunks.length !== 1) { const all = new Uint8Array(this.size); let o = 0; for (const c of this.chunks) { all.set(c, o); o += c.length; } this.chunks = [all]; }
    return this.chunks[0];
  }
  reset(message) { this.chunks = []; this.size = 0; this.need = null; this.onError(new Error(message)); }
  push(chunk) {
    this.chunks.push(chunk); this.size += chunk.length;
    const out = [];
    for (;;) {
      if (this.need == null) {
        if (!this.size) break;
        const buf = this.flat(); const end = indexOfHeaderEnd(buf, MAX_HEADER);
        if (end < 0) { if (buf.length >= MAX_HEADER) this.reset('DAP header too long'); break; }
        const header = decoder.decode(buf.subarray(0, end));
        this.chunks = [buf.subarray(end + 4)]; this.size = buf.length - end - 4;
        const m = /Content-Length:\s*(\d+)/i.exec(header);
        if (!m) { this.onError(new Error('DAP header without Content-Length: ' + header.slice(0, 200))); continue; }
        if (Number(m[1]) > MAX_MESSAGE) { this.reset(`DAP message too large (${m[1]} bytes)`); break; }
        this.need = Number(m[1]);
      }
      if (this.size < this.need) break;
      const buf = this.flat(); const text = decoder.decode(buf.subarray(0, this.need));
      this.chunks = [buf.subarray(this.need)]; this.size = buf.length - this.need; this.need = null;
      let msg;
      try { msg = JSON.parse(text); } catch (e) { this.onError(new Error('Invalid DAP message: ' + e.message)); continue; }
      if (msg && typeof msg === 'object' && !Array.isArray(msg)) out.push(msg); else this.onError(new Error('DAP message is not an object'));
    }
    return out;
  }
}

// ---- ${variable} substitution
const splitPath = (p) => { const i = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\')); return i < 0 ? ['', p] : [p.slice(0, i), p.slice(i + 1)]; };
function envLookup(env, name) {
  if (Object.hasOwn(env, name)) return env[name];
  const key = Object.keys(env).find((k) => k.toLowerCase() === name.toLowerCase()); // Windows env names are case-insensitive
  return key ? env[key] : '';
}
/** Replaces ${file}, ${workspaceFolder}, ${fileDirname}, ${fileBasenameNoExtension}, ${env:NAME} and friends in strings, arrays and objects. Unknown variables are left as written. */
export function substituteVariables(value, { file = '', workspaceFolder = '', env = {} } = {}) {
  const [dir, base] = splitPath(file); const dot = base.lastIndexOf('.');
  const vars = {
    file, fileDirname: dir, fileBasename: base, fileBasenameNoExtension: dot > 0 ? base.slice(0, dot) : base, fileExtname: dot > 0 ? base.slice(dot) : '',
    workspaceFolder, workspaceFolderBasename: splitPath(workspaceFolder)[1],
    relativeFile: workspaceFolder && file.startsWith(workspaceFolder) ? file.slice(workspaceFolder.length).replace(/^[\\/]+/, '') : file,
    pathSeparator: file.includes('\\') || workspaceFolder.includes('\\') ? '\\' : '/',
  };
  const sub = (v) => {
    if (typeof v === 'string') return v.replace(/\$\{([^}]+)\}/g, (all, name) => (name.startsWith('env:') ? envLookup(env, name.slice(4)) : Object.hasOwn(vars, name) ? vars[name] : all));
    if (Array.isArray(v)) return v.map(sub);
    if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, sub(x)]));
    return v;
  };
  return sub(value);
}

// ---- launch.json
export const LAUNCH_FILE = '.textmason/launch.json';
/** Parses .textmason/launch.json (comments and trailing commas allowed) and returns its configurations. */
export function parseLaunchJson(text) {
  let data;
  try { data = JSON.parse(stripJsonComments(text)); } catch (e) { throw new Error(`${LAUNCH_FILE}: ${e.message}`); }
  const list = Array.isArray(data?.configurations) ? data.configurations : null;
  if (!list) throw new Error(`${LAUNCH_FILE}: expected an object with a "configurations" array`);
  list.forEach((c, i) => {
    if (!c || typeof c.name !== 'string' || typeof c.type !== 'string' || !['launch', 'attach'].includes(c.request)) throw new Error(`${LAUNCH_FILE}: configuration ${i + 1} needs "name", "type" and "request" ("launch" or "attach")`);
  });
  return list;
}

export const LAUNCH_TEMPLATES = [
  { label: 'Python (debugpy)', detail: 'pip install debugpy', config: { name: 'Python: current file', type: 'python', request: 'launch', program: '${file}', cwd: '${fileDirname}', console: 'internalConsole', justMyCode: true } },
  { label: 'Python: attach (debugpy)', detail: 'python -m debugpy --listen 5678 app.py', config: { name: 'Python: attach', type: 'python', request: 'attach', connect: { host: '127.0.0.1', port: 5678 } } },
  { label: 'Node.js (js-debug)', detail: 'needs the "debug.jsDebugPath" setting', config: { name: 'Node.js: current file', type: 'pwa-node', request: 'launch', program: '${file}', cwd: '${workspaceFolder}', console: 'internalConsole' } },
  { label: 'Go (Delve)', detail: 'go install github.com/go-delve/delve/cmd/dlv@latest', config: { name: 'Go: package', type: 'go', request: 'launch', mode: 'debug', program: '${fileDirname}' } },
  { label: 'C/C++/Rust (lldb-dap)', detail: 'LLVM lldb-dap or lldb-vscode', config: { name: 'Native: lldb', type: 'lldb-dap', request: 'launch', program: '${workspaceFolder}/a.out', args: [], cwd: '${workspaceFolder}', stopOnEntry: false } },
  { label: 'C/C++/Rust (gdb 14+)', detail: 'gdb -i dap', config: { name: 'Native: gdb', type: 'gdb', request: 'launch', program: '${workspaceFolder}/a.out', args: [], cwd: '${workspaceFolder}' } },
  { label: '.NET (netcoredbg)', detail: 'netcoredbg --interpreter=vscode', config: { name: '.NET: launch', type: 'coreclr', request: 'launch', program: '${workspaceFolder}/bin/Debug/net8.0/app.dll', args: [], cwd: '${workspaceFolder}', stopAtEntry: false } },
  { label: 'Java (jdtls + java-debug)', detail: 'needs the "debug.javaDebugPort" setting', config: { name: 'Java: launch', type: 'java', request: 'launch', mainClass: '${fileBasenameNoExtension}', projectName: '' } },
  { label: 'Custom adapter (command)', detail: 'any program that speaks DAP on stdin/stdout', config: { name: 'Custom adapter', type: 'custom', request: 'launch', adapter: { command: 'my-debug-adapter', args: [] }, program: '${file}' } },
  { label: 'Custom adapter (host/port)', detail: 'an adapter already listening on a TCP port', config: { name: 'Custom adapter (TCP)', type: 'custom', request: 'attach', adapter: { host: '127.0.0.1', port: 4711 } } },
];

export function launchFileText(configurations) {
  return '// TextMason launch configurations. Variables: ${file} ${workspaceFolder} ${fileDirname} ${fileBasenameNoExtension} ${env:NAME}\n'
    + '// "adapter": {"command", "args"} or {"host", "port"} runs any Debug Adapter Protocol adapter.\n'
    + JSON.stringify({ version: '0.2.0', configurations }, null, 2) + '\n';
}

/**
 * Which adapter to start for a configuration. Returns {command, args, fallbacks?} (stdio),
 * {command, args, port: 0} (adapter started as a TCP server on a free port, "${port}" in args) or {host, port} (connect only).
 */
export function adapterFor(cfg, { platform = 'linux', settings = {} } = {}) {
  const S = (k, d) => settings[k] || d;
  if (cfg.debugServer) return { host: '127.0.0.1', port: Number(cfg.debugServer) };
  if (cfg.adapter) {
    const a = cfg.adapter;
    if (a.command) return { command: a.command, args: a.args || [], cwd: a.cwd, env: a.env, ...(a.port != null ? { port: Number(a.port), host: a.host || '127.0.0.1' } : {}) };
    if (a.port) return { host: a.host || '127.0.0.1', port: Number(a.port) };
    throw new Error(`"${cfg.name}": "adapter" needs "command" or "port"`);
  }
  switch (cfg.type) {
    case 'python': case 'debugpy':
      return { command: S('debug.pythonPath', platform === 'win32' ? 'py' : 'python3'), args: ['-m', 'debugpy.adapter'] };
    case 'node': case 'pwa-node': {
      const dir = settings['debug.jsDebugPath'];
      if (!dir) throw new Error('Node.js debugging needs the "debug.jsDebugPath" setting: the folder of the vscode-js-debug standalone DAP server (js-debug-dap-<version>.tar.gz from its GitHub releases).');
      return { command: S('debug.nodePath', 'node'), args: [`${dir.replace(/[\\/]+$/, '')}/src/dapDebugServer.js`, '${port}', '127.0.0.1'], port: 0 };
    }
    case 'go': return { command: S('debug.dlvPath', 'dlv'), args: ['dap', '--listen', '127.0.0.1:${port}'], port: 0 };
    case 'lldb': case 'lldb-dap': return settings['debug.lldbDapPath'] ? { command: settings['debug.lldbDapPath'], args: [] } : { command: 'lldb-dap', fallbacks: ['lldb-vscode'], args: [] };
    case 'gdb': return { command: S('debug.gdbPath', 'gdb'), args: ['-i', 'dap'] };
    case 'coreclr': case 'netcoredbg': return { command: S('debug.netcoredbgPath', 'netcoredbg'), args: ['--interpreter=vscode'] };
    case 'java': {
      const port = cfg.debugPort || settings['debug.javaDebugPort'];
      if (!port) throw new Error('Java debugging connects to the java-debug plugin inside jdtls. Run the jdtls command "vscode.java.startDebugSession" and put the port it returns in the "debug.javaDebugPort" setting (or "debugPort" in the configuration).');
      return { host: '127.0.0.1', port: Number(port) };
    }
    default: throw new Error(`Unknown debug type "${cfg.type}". Use a preset type or add "adapter": {"command", "args"} or {"host", "port"}.`);
  }
}

/** Launch/attach arguments sent to the adapter: the configuration minus TextMason-only keys. */
export function launchArguments(cfg) {
  const { adapter, debugServer, debugPort, ...rest } = cfg;
  return rest;
}

/** Formats a DAP error response: message or body.error.format with {variables} filled in. */
export function formatError(res) {
  const e = res.body?.error;
  if (typeof e?.format === 'string') return e.format.replace(/\{(\w+)\}/g, (all, k) => (e.variables && Object.hasOwn(e.variables, k) ? String(e.variables[k]) : all));
  return typeof res.message === 'string' && res.message ? res.message : `${res.command} failed`;
}
