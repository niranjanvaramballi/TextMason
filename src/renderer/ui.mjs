// Generic UI primitives: quick pick, input box, form dialog, confirm, toast, context menu, banners.
import { el, fuzzy, highlight, escapeHtml } from './util.mjs';

let openOverlay = null;
export const isOverlayOpen = () => !!openOverlay;
function closeOverlay() { if (openOverlay) { openOverlay.remove(); openOverlay = null; } }

/**
 * Quick pick. items: [{label, description?, detail?, keys?, separator?, value?}] or async (query) => items.
 * opts: {placeholder, title, value, matchOnDescription, onChange(query), dynamic:boolean}
 * Resolves to the chosen item, or {custom: query} if opts.allowCustom and nothing matched, or null.
 */
export function quickPick(items, opts = {}) {
  closeOverlay();
  return new Promise((resolve) => {
    let filtered = []; let active = 0; let done = false;
    const input = el('input', { class: 'input qp-input', placeholder: opts.placeholder || '', value: opts.value || '', 'aria-label': opts.placeholder || 'Quick pick', spellcheck: 'false' });
    const list = el('div', { class: 'qp-list', role: 'listbox' });
    const box = el('div', { class: 'quickpick', role: 'dialog' }, opts.title ? el('div', { class: 'qp-title' }, opts.title) : null, input, list);
    const overlay = el('div', { class: 'overlay', onmousedown: (e) => { if (e.target === overlay) finish(null); } }, box);
    document.getElementById('overlay-host').append(overlay); openOverlay = overlay;
    const finish = (v) => { if (done) return; done = true; closeOverlay(); resolve(v); };
    async function refresh() {
      const q = input.value;
      let src = typeof items === 'function' ? await items(q) : items;
      if (opts.dynamic) filtered = src.map((it) => ({ it, m: null }));
      else if (!q.trim()) filtered = src.map((it) => ({ it, m: null }));
      else {
        filtered = src.filter((it) => !it.separator).map((it) => {
          const m = fuzzy(q, it.label) || (opts.matchOnDescription && it.description && fuzzy(q, it.description) && { score: -50, indices: [] });
          return m ? { it, m } : null;
        }).filter(Boolean).sort((a, b) => b.m.score - a.m.score);
      }
      active = Math.min(active, Math.max(0, filtered.length - 1));
      render();
      opts.onChange?.(q);
    }
    function render() {
      list.innerHTML = '';
      filtered.slice(0, 500).forEach(({ it, m }, i) => {
        if (it.separator) { list.append(el('div', { class: 'qp-sep' }, it.label)); return; }
        const row = el('div', { class: 'qp-item' + (i === active ? ' active' : ''), role: 'option', onmousedown: (e) => { e.preventDefault(); finish(it); } });
        row.append(el('span', { class: 'l', html: (it.iconHtml || '') + highlight(it.label, m?.indices) }));
        if (it.description) row.append(el('span', { class: 'd' }, it.description));
        if (it.keys) row.append(el('span', { class: 'k', html: it.keys.split(' ').map((k) => `<span class="kbd">${escapeHtml(k)}</span>`).join('') }));
        list.append(row);
      });
      if (!filtered.length) list.append(el('div', { class: 'qp-item muted' }, opts.emptyText || (opts.allowCustom ? 'Press Enter to use this value' : 'No matching items')));
      list.querySelector('.active')?.scrollIntoView({ block: 'nearest' });
    }
    const move = (d) => { const n = filtered.length; if (!n) return; do { active = (active + d + n) % n; } while (filtered[active].it.separator && n > 1); render(); };
    input.addEventListener('input', () => { active = 0; refresh(); });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') { e.preventDefault(); move(1); } else if (e.key === 'ArrowUp') { e.preventDefault(); move(-1); }
      else if (e.key === 'PageDown') { e.preventDefault(); move(10); } else if (e.key === 'PageUp') { e.preventDefault(); move(-10); }
      else if (e.key === 'Enter') { e.preventDefault(); const f = filtered[active]?.it; finish(f && !f.separator ? f : opts.allowCustom ? { custom: input.value } : null); }
      else if (e.key === 'Escape') { e.preventDefault(); finish(null); }
      else if (e.key === 'Tab' && opts.onTab) { e.preventDefault(); opts.onTab(input); }
      e.stopPropagation();
    });
    refresh(); input.focus(); if (opts.selectValue !== false) input.select();
  });
}

export const inputBox = async (opts = {}) => {
  const r = await quickPick([], { ...opts, allowCustom: true, emptyText: opts.prompt || 'Press Enter to confirm, Escape to cancel', dynamic: true });
  if (!r) return null; const v = r.custom ?? '';
  if (opts.validate) { const err = opts.validate(v); if (err) { toast(err, 'err'); return inputBox({ ...opts, value: v }); } }
  return v;
};

/**
 * Form dialog. fields: [{id, label, type:'text'|'number'|'select'|'checkbox'|'textarea', value, options:[[v,l]], placeholder, half}]
 * Resolves to {id: value} or null.
 */
export function formDialog(title, fields, { okLabel = 'OK', description } = {}) {
  closeOverlay();
  return new Promise((resolve) => {
    const inputs = {};
    const body = el('div', { class: 'grid' });
    for (const f of fields) {
      let inp;
      if (f.type === 'select') { inp = el('select', { class: 'input' }); for (const [v, l] of f.options) inp.append(el('option', { value: v, selected: String(v) === String(f.value) }, l)); }
      else if (f.type === 'checkbox') inp = el('input', { type: 'checkbox', checked: !!f.value });
      else if (f.type === 'textarea') inp = el('textarea', { class: 'input mono', rows: f.rows || 6, placeholder: f.placeholder || '' }, f.value ?? '');
      else inp = el('input', { class: 'input', type: f.type || 'text', value: f.value ?? '', placeholder: f.placeholder || '', step: f.step || null });
      inputs[f.id] = inp;
      const wrap = f.type === 'checkbox' ? el('label', { class: 'check', style: { gridColumn: f.half ? 'auto' : '1 / -1' } }, inp, f.label) : el('div', { class: 'field', style: { gridColumn: f.half ? 'auto' : '1 / -1' } }, el('label', {}, f.label), inp);
      if (f.hint) wrap.append(el('div', { class: 'muted small' }, f.hint));
      body.append(wrap);
    }
    const finish = (ok) => {
      closeOverlay();
      if (!ok) return resolve(null);
      const out = {}; for (const f of fields) { const i = inputs[f.id]; out[f.id] = f.type === 'checkbox' ? i.checked : f.type === 'number' ? Number(i.value) : i.value; }
      resolve(out);
    };
    const dlg = el('div', { class: 'dialog', role: 'dialog', 'aria-label': title }, el('h2', {}, title), description ? el('p', { class: 'muted small', style: { margin: '-6px 10px 10px' } }, description) : null, body,
      el('div', { class: 'actions' }, el('button', { class: 'btn', onclick: () => finish(false) }, 'Cancel'), el('button', { class: 'btn primary', onclick: () => finish(true) }, okLabel)));
    const overlay = el('div', { class: 'overlay', onmousedown: (e) => { if (e.target === overlay) finish(false); } }, dlg);
    dlg.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Escape') finish(false); if (e.key === 'Enter' && e.target.tagName !== 'TEXTAREA') { e.preventDefault(); finish(true); } });
    document.getElementById('overlay-host').append(overlay); openOverlay = overlay;
    (Object.values(inputs)[0])?.focus();
  });
}

/** Read-only info dialog with optional preformatted text. */
export function infoDialog(title, text, { mono = false } = {}) {
  closeOverlay();
  const dlg = el('div', { class: 'dialog' }, el('h2', {}, title), el('div', { class: (mono ? 'mono ' : '') + 'pad', style: { whiteSpace: 'pre-wrap', maxHeight: '60vh', overflow: 'auto' } }, text), el('div', { class: 'actions' }, el('button', { class: 'btn primary', onclick: () => closeOverlay() }, 'Close')));
  const overlay = el('div', { class: 'overlay', onmousedown: (e) => { if (e.target === overlay) closeOverlay(); } }, dlg);
  dlg.tabIndex = -1; dlg.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Escape' || e.key === 'Enter') closeOverlay(); });
  document.getElementById('overlay-host').append(overlay); openOverlay = overlay; dlg.focus();
}

/** Native message box via main. Returns button index. */
export const ask = (message, buttons, opts = {}) => window.textmason.invoke('dialog:message', { message, buttons, ...opts });

export function toast(message, kind = 'info', { timeout = 4000, actions = [] } = {}) {
  const t = el('div', { class: 'toast ' + kind, role: 'status' }, el('span', {}, message));
  for (const a of actions) t.append(el('button', { class: 'btn small', onclick: () => { a.run(); t.remove(); } }, a.label));
  document.getElementById('toast-host').append(t);
  if (timeout) setTimeout(() => t.remove(), timeout);
  return t;
}

export function contextMenu(x, y, items) {
  document.querySelectorAll('.ctxmenu').forEach((m) => m.remove());
  const m = el('div', { class: 'ctxmenu', role: 'menu' });
  for (const it of items) {
    if (it === '-') { m.append(el('hr')); continue; }
    m.append(el('div', { role: 'menuitem', onclick: () => { m.remove(); it.run(); } }, it.label));
  }
  document.body.append(m);
  const r = m.getBoundingClientRect(); m.style.left = Math.min(x, innerWidth - r.width - 4) + 'px'; m.style.top = Math.min(y, innerHeight - r.height - 4) + 'px';
  setTimeout(() => document.addEventListener('mousedown', function h(e) { if (!m.contains(e.target)) { m.remove(); document.removeEventListener('mousedown', h); } }), 0);
}

/** Banner above editors; returns remove(). */
export function banner(message, kind = 'info', actions = [], key = null) {
  const host = document.getElementById('banner-host');
  if (key) host.querySelector(`[data-key="${CSS.escape(key)}"]`)?.remove();
  const b = el('div', { class: 'banner ' + kind, 'data-key': key || '' }, el('span', { class: 'msg' }, message));
  const remove = () => b.remove();
  for (const a of actions) b.append(el('button', { class: 'btn small' + (a.primary ? ' primary' : ''), onclick: () => { a.run(); if (a.keepOpen !== true) remove(); } }, a.label));
  b.append(el('button', { class: 'icon-btn', title: 'Dismiss', onclick: remove, html: '<svg class="i sm" viewBox="0 0 24 24"><path d="m7 7 10 10M17 7 7 17"/></svg>' }));
  host.append(b); return remove;
}
export const removeBanner = (key) => document.querySelector(`#banner-host [data-key="${CSS.escape(key)}"]`)?.remove();
