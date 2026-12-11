// Apply .editorconfig to opened documents (FR-E05).
import { resolveEditorConfig } from '/core/editorconfig.mjs';
import { invoke, dirname } from '../util.mjs';
import { emitter } from '../state.mjs';

const cache = new Map(); // dir -> text|null
async function readConfig(dir) {
  if (cache.has(dir)) return cache.get(dir);
  const p = dir + (window.textmason.platform === 'win32' ? '\\' : '/') + '.editorconfig';
  const st = await invoke('fs:stat', p); const text = st.exists ? await invoke('fs:readText', p).catch(() => null) : null;
  cache.set(dir, text); return text;
}
emitter.on('doc:saved', (d) => { if (d.path && d.path.endsWith('.editorconfig')) cache.clear(); });

export async function applyEditorConfig(doc) {
  if (!doc.path || doc.kind !== 'text') return;
  const configs = []; let dir = dirname(doc.path); let guard = 0;
  while (dir && guard++ < 40) {
    const t = await readConfig(dir); if (t != null) { configs.push({ dir, text: t }); if (/^\s*root\s*=\s*true/im.test(t)) break; }
    const up = dirname(dir); if (up === dir) break; dir = up;
  }
  if (!configs.length) return;
  const p = resolveEditorConfig(doc.path, configs); doc.editorconfig = p;
  const opts = {};
  if (p.indent_style) opts.insertSpaces = p.indent_style === 'space';
  const size = p.indent_size === 'tab' ? +p.tab_width : +p.indent_size; if (size > 0) { opts.tabSize = +p.tab_width || size; opts.indentSize = size; }
  if (Object.keys(opts).length && doc.model && !doc.model.isDisposed()) doc.model.updateOptions(opts);
  if (p.end_of_line && !doc.model.getValue().match(/\r|\n/)) doc.eol = p.end_of_line.toUpperCase();
  if (p.charset && !doc.diskSize) doc.encoding = { 'utf-8': 'utf8', 'utf-8-bom': 'utf8bom', 'utf-16le': 'utf16le', 'utf-16be': 'utf16be', latin1: 'iso88591' }[p.charset] || doc.encoding;
  emitter.emit('status');
}
