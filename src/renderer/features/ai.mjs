// AI assistant side bar view: chat with Claude through the tm-ai service (ai:* channels, ai:event stream).
// Model text is only ever placed with textContent (via el()), never as HTML. Editor context is sent only when the
// user ticks "Include selection" or runs "AI: Explain Selection".
import { el, icon, invoke, on, basename } from '../util.mjs';
import { toast, formDialog } from '../ui.mjs';
import { state, emitter } from '../state.mjs';
import { registry } from '../commands.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { saveSettings } from './settings.mjs';
import { parseBlocks, toApiMessages, contextLabel } from '/core/aiText.mjs';
import * as wb from '../workbench.mjs';

const transcript = []; // {role, text, ctx?, error?, code?, pending?, id?, usage?, cancelled?}
let includeSelection = false;
let draft = '';
let running = null; // transcript entry being streamed
let available = true;
let hasKey = null;
const enabled = () => state.settings['ai.enabled'] !== false;

function editorContext() {
  const ed = wb.activeEditor(); const m = ed?.getModel(); const d = wb.activeDoc();
  if (!m) return null;
  const selection = ed.getSelections().map((s) => m.getValueInRange(s)).filter(Boolean).join(m.getEOL());
  return { fileName: d?.path ? basename(d.path) : d?.displayName || '', language: m.getLanguageId(), selection };
}

function insertAtCursor(text) {
  const ed = wb.activeEditor(); const m = ed?.getModel();
  if (!m) return toast('Open a file to insert into.', 'err');
  ed.focus(); m.pushStackElement();
  ed.executeEdits('textmason-ai', ed.getSelections().map((s) => ({ range: s, text, forceMoveMarkers: true })));
  m.pushStackElement();
}
const copy = (text) => invoke('clipboard:write', text).then(() => toast('Copied.', 'ok', { timeout: 1500 }), (e) => toast(e.message, 'err'));

// ------------------------------------------------------------------ rendering
function inlineNodes(inlines) {
  return inlines.map((i) => (i.type === 'code' ? el('code', { class: 'ai-code-inline' }, i.text) : i.type === 'bold' ? el('strong', {}, i.text) : i.type === 'italic' ? el('em', {}, i.text) : i.text));
}
function renderMarkdown(text) {
  const frag = el('div', { class: 'ai-md' });
  for (const b of parseBlocks(text)) {
    if (b.type === 'code') {
      frag.append(el('div', { class: 'ai-codeblock' },
        el('div', { class: 'ai-code-bar' }, el('span', { class: 'muted small' }, b.lang || 'code'),
          el('button', { class: 'icon-btn', title: 'Insert at Cursor', 'aria-label': 'Insert code at cursor', html: icon('down', 'sm'), onclick: () => insertAtCursor(b.code) }),
          el('button', { class: 'icon-btn', title: 'Copy', 'aria-label': 'Copy code', html: icon('clips', 'sm'), onclick: () => copy(b.code) })),
        el('pre', { class: 'mono' }, el('code', {}, b.code))));
    } else if (b.type === 'heading') frag.append(el('div', { class: 'ai-h' }, ...inlineNodes(b.inlines)));
    else if (b.type === 'list') frag.append(el(b.ordered ? 'ol' : 'ul', {}, ...b.items.map((it) => el('li', {}, ...inlineNodes(it)))));
    else frag.append(el('p', {}, ...inlineNodes(b.inlines)));
  }
  return frag;
}

function messageNode(t) {
  if (t.role === 'user') {
    return el('div', { class: 'ai-msg ai-user' }, el('div', { class: 'ai-who' }, 'You'), el('div', { class: 'ai-text' }, t.text), t.ctx ? el('div', { class: 'muted small' }, '+ ' + contextLabel(t.ctx)) : null);
  }
  const body = t.error ? el('div', { class: 'ai-error', role: 'alert' }, t.error)
    : t.text || t.pending ? renderMarkdown(t.text || '…') : el('div', { class: 'muted small' }, t.cancelled ? 'Stopped.' : 'No reply.');
  const actions = !t.pending && !t.error && t.text ? el('div', { class: 'ai-actions' },
    el('button', { class: 'btn', onclick: () => insertAtCursor(t.text) }, 'Insert at Cursor'),
    el('button', { class: 'btn', onclick: () => copy(t.text) }, 'Copy'),
    t.usage ? el('span', { class: 'muted small', title: 'Tokens used (input / output)' }, `${t.usage.inputTokens} / ${t.usage.outputTokens} tokens${t.cancelled ? ' · stopped' : ''}`) : null) : null;
  const fix = t.error && (t.code === 'auth' || t.code === 'no_key') ? el('div', { class: 'btn-row' }, el('button', { class: 'btn', onclick: () => registry.run('ai.setApiKey') }, 'Set API Key')) : null;
  const n = el('div', { class: 'ai-msg ai-assistant' + (t.pending ? ' pending' : '') }, el('div', { class: 'ai-who' }, 'Claude'), body, actions, fix);
  t.node = n;
  return n;
}

let log = null; let input = null; let sendBtn = null;
function render(body) {
  const wrap = el('div', { class: 'ai-view' }); body.append(wrap);
  if (!available) { wrap.append(el('div', { class: 'pad muted' }, 'The AI assistant needs the current TextMason version.')); return; }
  if (!enabled()) {
    wrap.append(el('div', { class: 'pad muted' }, 'The AI assistant is turned off.'), el('div', { class: 'btn-row' }, el('button', { class: 'btn primary', onclick: () => saveSettings({ 'ai.enabled': true }) }, 'Turn On')));
    return;
  }
  log = el('div', { class: 'ai-log', role: 'log', 'aria-live': 'polite', 'aria-label': 'AI chat' });
  if (!transcript.length) {
    log.append(el('div', { class: 'pad muted small' }, hasKey === false
      ? 'Add your Anthropic API key to start. It is kept in your system\'s credential store, never in a file.'
      : 'Ask about your code. Tick "Include selection" to send the current file name, language and selected text with your message.'));
    if (hasKey === false) log.append(el('div', { class: 'btn-row' }, el('button', { class: 'btn primary', onclick: () => registry.run('ai.setApiKey') }, 'Set API Key')));
  }
  for (const t of transcript) log.append(messageNode(t));
  input = el('textarea', { class: 'input ai-input', rows: 3, placeholder: 'Ask Claude… (Enter to send, Shift+Enter for a new line)', 'aria-label': 'Message to Claude' }, draft);
  input.addEventListener('input', () => { draft = input.value; });
  input.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); } });
  const toggle = el('input', { type: 'checkbox', checked: includeSelection, onchange: (e) => { includeSelection = e.target.checked; } });
  sendBtn = el('button', { class: 'btn primary', onclick: () => (running ? stop() : send()) }, running ? 'Stop' : 'Send');
  wrap.append(log, el('div', { class: 'ai-compose' }, input, el('div', { class: 'ai-compose-row' },
    el('label', { class: 'check', title: 'Send the current file name, language and selection with the message' }, toggle, 'Include selection'),
    el('span', { class: 'spacer' }), sendBtn)));
  requestAnimationFrame(() => { log.scrollTop = log.scrollHeight; });
}
const rerender = () => refreshView('ai');

/** Re-render only the streaming message when it is on screen; much cheaper than rebuilding the view per delta. */
function updateRunning(t) {
  if (!t.node || !t.node.isConnected) return;
  const atBottom = log && log.scrollHeight - log.scrollTop - log.clientHeight < 40;
  t.node.replaceWith(messageNode(t));
  if (atBottom) log.scrollTop = log.scrollHeight;
}

// ------------------------------------------------------------------ chat
async function send(text = draft, { ctx = includeSelection ? editorContext() : null } = {}) {
  text = String(text || '').trim();
  if (!text || running) return;
  if (!enabled()) return toast('The AI assistant is turned off (setting ai.enabled).', 'err');
  if (!(await refreshKey())) { rerender(); return registry.run('ai.setApiKey'); }
  const user = { role: 'user', text, ctx: ctx || undefined };
  const messages = toApiMessages([...transcript, user]);
  transcript.push(user);
  const reply = { role: 'assistant', text: '', pending: true };
  transcript.push(reply); running = reply; draft = ''; rerender();
  try {
    reply.id = await invoke('ai:chat', { messages, context: ctx || undefined });
  } catch (e) {
    Object.assign(reply, { pending: false, error: e.message, code: /API key/.test(e.message) ? 'no_key' : undefined }); running = null; rerender();
  }
}
function newChat() { if (running) stop(); transcript.length = 0; running = null; rerender(); }
function stop() { if (running?.id) invoke('ai:cancel', running.id).catch(() => {}); }

function onEvent(ev) {
  const t = transcript.find((x) => x.pending && x.id === ev?.id); if (!t) return; // a finished request gets no more events
  if (ev.type === 'delta') { t.text += ev.text || ''; updateRunning(t); return; }
  t.pending = false;
  if (ev.type === 'done') Object.assign(t, { usage: ev.usage, cancelled: !!ev.cancelled });
  else Object.assign(t, { error: ev.text || 'The request failed.', code: ev.code });
  if (t.code === 'auth') hasKey = null;
  if (running === t) running = null;
  rerender();
}

async function refreshKey() {
  try { hasKey = await invoke('ai:hasKey'); } catch { hasKey = false; }
  return hasKey;
}

// ------------------------------------------------------------------ key and settings
async function setApiKey() {
  const had = await refreshKey();
  const r = await formDialog('Claude API Key', [
    { id: 'key', label: 'API key', type: 'password', placeholder: had ? 'A key is saved. Paste a new one to replace it.' : 'sk-ant-…', hint: 'Create a key at console.anthropic.com. It is stored in your system\'s credential store (Windows Credential Manager, macOS Keychain or Secret Service), never in a file.' },
    ...(had ? [{ id: 'clear', label: 'Remove the saved key', type: 'checkbox', value: false }] : []),
  ], { okLabel: 'Save' });
  if (!r) return;
  try {
    if (r.clear) { await invoke('ai:clearKey'); toast('API key removed.', 'ok'); }
    else if (r.key) { await invoke('ai:setKey', r.key); toast('API key saved.', 'ok'); }
  } catch (e) { toast(e.message, 'err'); }
  await refreshKey(); rerender();
}

async function aiSettings() {
  const s = state.settings;
  let models = [];
  try { models = (await invoke('ai:models')).models || []; } catch { /* the field below still accepts the current value */ }
  const current = s['ai.model'] || models[0]?.id || '';
  if (current && !models.some((m) => m.id === current)) models.unshift({ id: current, name: current });
  const had = await refreshKey();
  const r = await formDialog('AI Assistant', [
    { id: 'ai.enabled', label: 'Enable the AI assistant', type: 'checkbox', value: enabled() },
    { id: 'ai.model', label: 'Model', type: 'select', value: current, options: models.map((m) => [m.id, m.name === m.id ? m.id : `${m.name} (${m.id})`]), half: true },
    { id: 'ai.maxTokens', label: 'Max reply length (tokens)', type: 'number', value: s['ai.maxTokens'] || 8192, half: true },
    { id: 'key', label: had ? 'API key (saved; paste a new one to replace it)' : 'API key', type: 'password', placeholder: had ? '••••••••' : 'sk-ant-…' },
    ...(had ? [{ id: 'clear', label: 'Remove the saved API key', type: 'checkbox', value: false }] : []),
  ], { okLabel: 'Save', description: 'Messages are sent to Anthropic only when you press Send. The key stays in your system credential store.' });
  if (!r) return;
  const max = Math.max(1, Math.min(128000, Math.round(Number(r['ai.maxTokens']) || 8192)));
  await saveSettings({ 'ai.enabled': r['ai.enabled'], 'ai.model': r['ai.model'] || undefined, 'ai.maxTokens': max });
  try {
    if (r.clear) await invoke('ai:clearKey'); else if (r.key) await invoke('ai:setKey', r.key);
  } catch (e) { toast(e.message, 'err'); }
  await refreshKey(); rerender();
}

async function openChat() {
  const { revealView } = await import('../app.mjs');
  revealView('ai'); setTimeout(() => input?.focus(), 0);
}

export function installAi() {
  try { on('ai:event', onEvent); } catch { available = false; } // the Electron build has no AI service
  registerView('ai', 'AI Assistant', render, () => [
    { icon: 'trash', title: 'New Chat', run: newChat },
    { icon: 'settings', title: 'AI Settings', run: aiSettings },
  ]);
  emitter.on('settings', () => rerender());
  if (available) refreshKey().then(rerender);
  const R = (id, title, run) => registry.register(id, { title, run, category: 'AI' });
  R('ai.openChat', 'Open Chat', openChat);
  R('ai.explainSelection', 'Explain Selection', async () => {
    const ctx = editorContext();
    if (!ctx?.selection) return toast('Select some code or text first.', 'err');
    await openChat(); send('Explain the selected code.', { ctx });
  });
  R('ai.setApiKey', 'Set API Key', setApiKey);
  R('ai.settings', 'Settings', aiSettings);
  R('ai.newChat', 'New Chat', newChat);
}
