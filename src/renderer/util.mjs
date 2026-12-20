// Small DOM and path helpers shared by the workbench.
export const $ = (sel, root = document) => root.querySelector(sel);
export function el(tag, attrs = {}, ...children) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') n.className = v; else if (k === 'style' && typeof v === 'object') Object.assign(n.style, v);
    else if (k.startsWith('on') && typeof v === 'function') n.addEventListener(k.slice(2), v);
    else if (k === 'html') n.innerHTML = v; else if (k in n && typeof v !== 'string') n[k] = v; else n.setAttribute(k, v === true ? '' : v);
  }
  for (const c of children.flat()) if (c != null && c !== false) n.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return n;
}
export const escapeHtml = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
export function debounce(fn, ms) { let t; const d = (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; d.flush = (...a) => { clearTimeout(t); fn(...a); }; d.cancel = () => clearTimeout(t); return d; }
export const sep = () => (window.textmason.platform === 'win32' ? '\\' : '/');
export const basename = (p) => (p ? p.replace(/[\\/]+$/, '').split(/[\\/]/).pop() : '');
export const dirname = (p) => { const i = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\')); return i > 0 ? p.slice(0, i) : p; };
export const extname = (p) => { const b = basename(p); const i = b.lastIndexOf('.'); return i > 0 ? b.slice(i).toLowerCase() : ''; };
export const joinPath = (a, b) => (a.endsWith('/') || a.endsWith('\\') ? a + b : a + sep() + b);
export const samePath = (a, b) => !!a && !!b && (window.textmason.platform === 'linux' ? a === b : a.toLowerCase() === b.toLowerCase());
export const relPath = (root, p) => (root && p && p.toLowerCase().startsWith(root.toLowerCase()) ? p.slice(root.length).replace(/^[\\/]/, '') : p);
export const fmtBytes = (n) => (n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : n < 1073741824 ? (n / 1048576).toFixed(1) + ' MB' : (n / 1073741824).toFixed(2) + ' GB');
export const uid = () => Math.random().toString(36).slice(2, 10) + Date.now().toString(36).slice(-4);
export const invoke = (ch, ...a) => window.textmason.invoke(ch, ...a);
export const on = (ch, cb) => window.textmason.on(ch, cb);
export const stripAnsi = (s) => s.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b[()][AB012]/g, '');

/** Fuzzy match: returns {score, indices} or null. */
export function fuzzy(query, text) {
  if (!query) return { score: 0, indices: [] };
  const q = query.toLowerCase(), t = text.toLowerCase(); const idx = []; let ti = 0, score = 0, prev = -2;
  for (let qi = 0; qi < q.length; qi++) {
    const c = q[qi]; if (c === ' ') continue;
    ti = t.indexOf(c, ti); if (ti < 0) return null;
    score += ti === prev + 1 ? 5 : 1; if (ti === 0 || /[\s/\\._-]/.test(t[ti - 1]) || (text[ti] !== t[ti])) score += 3;
    idx.push(ti); prev = ti; ti++;
  }
  return { score: score - t.length * 0.01, indices: idx };
}
export function highlight(text, indices) {
  if (!indices || !indices.length) return escapeHtml(text);
  const set = new Set(indices); let out = '';
  for (let i = 0; i < text.length; i++) out += set.has(i) ? `<mark>${escapeHtml(text[i])}</mark>` : escapeHtml(text[i]);
  return out;
}

// Inline SVG icons, drawn in-house (IP-06)
const P = {
  files: '<path d="M6 3h7l5 5v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z"/><path d="M13 3v5h5"/>',
  search: '<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/>',
  outline: '<path d="M5 6h14M8 12h11M8 18h11"/><circle cx="5" cy="12" r="1"/><circle cx="5" cy="18" r="1"/>',
  clips: '<rect x="6" y="4" width="12" height="17" rx="2"/><path d="M9 4V3h6v1M9 10h6M9 14h6M9 18h3"/>',
  macro: '<circle cx="12" cy="12" r="8"/><circle cx="12" cy="12" r="3" fill="currentColor"/>',
  git: '<circle cx="6" cy="5" r="2"/><circle cx="6" cy="19" r="2"/><circle cx="18" cy="7" r="2"/><path d="M6 7v10M18 9c0 5-7 4-11 8"/>',
  terminal: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3M12 15h5"/>',
  settings: '<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M4.9 19.1 7 17M17 7l2.1-2.1"/>',
  close: '<path d="m7 7 10 10M17 7 7 17"/>',
  newfile: '<path d="M6 3h7l5 5v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z"/><path d="M12 11v6M9 14h6"/>',
  newfolder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M12 10v6M9 13h6"/>',
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  refresh: '<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7"/>',
  collapse: '<path d="m7 15 5-5 5 5"/>',
  split: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M12 4v16"/>',
  play: '<path d="M8 5v14l11-7z"/>', stop: '<rect x="6" y="6" width="12" height="12" rx="1"/>', record: '<circle cx="12" cy="12" r="6" fill="currentColor"/>',
  plus: '<path d="M12 5v14M5 12h14"/>', trash: '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13"/>', edit: '<path d="M4 20h4L19 9l-4-4L4 16z"/>',
  up: '<path d="m6 15 6-6 6 6"/>', down: '<path d="m6 9 6 6 6-6"/>', external: '<path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/>',
  logo: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9h5M7 12h7M7 15h4"/><path d="m15 17 5-5"/>',
  tools: '<path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L4 17l3 3 5.3-5.3a4 4 0 0 0 5.4-5.4l-2.5 2.5-2.4-.6-.6-2.4z"/>',
  debug: '<path d="M7 4v16l8-8z"/><circle cx="18" cy="17" r="3"/><path d="M18 12v2M21.5 14.5l-1.4 1M14.5 14.5l1.4 1"/>', // ---- debug
  ai: '<path d="M11 3l1.9 5.1L18 10l-5.1 1.9L11 17l-1.9-5.1L4 10l5.1-1.9z"/><path d="M18 14l.8 2.2L21 17l-2.2.8L18 20l-.8-2.2L15 17l2.2-.8z"/>', // ---- ai
  remote: '<rect x="3" y="4" width="18" height="11" rx="1.5"/><path d="M8 19h8M12 15v4M7 9.5l2 1.5-2 1.5M11 12.5h4"/>', // ---- remote
};
export const icon = (name, cls = '') => `<svg class="i ${cls}" viewBox="0 0 24 24" aria-hidden="true">${P[name] || ''}</svg>`;
