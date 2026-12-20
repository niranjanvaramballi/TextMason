// Test-only: keyboard and mouse input for the UAT suite in the Tauri app, installed in the page by test/uat/run-tauri.mjs.
// Electron's sendInputEvent has no Tauri equivalent on all three systems, so input is synthesised as DOM events with the
// fields Monaco, xterm.js and TextMason's keymap read (key, code, keyCode, charCode, modifiers), and the browser's default
// actions (text insertion, deletion, select all, focus on click) are carried out when no handler cancels the event.
(() => {
  const NAMED = {
    Enter: ['Enter', 'Enter', 13], Tab: ['Tab', 'Tab', 9], Escape: ['Escape', 'Escape', 27], Space: [' ', 'Space', 32],
    Backspace: ['Backspace', 'Backspace', 8], Delete: ['Delete', 'Delete', 46], Insert: ['Insert', 'Insert', 45],
    Home: ['Home', 'Home', 36], End: ['End', 'End', 35], PageUp: ['PageUp', 'PageUp', 33], PageDown: ['PageDown', 'PageDown', 34],
    Up: ['ArrowUp', 'ArrowUp', 38], Down: ['ArrowDown', 'ArrowDown', 40], Left: ['ArrowLeft', 'ArrowLeft', 37], Right: ['ArrowRight', 'ArrowRight', 39],
  };
  for (let i = 1; i <= 12; i++) NAMED['F' + i] = ['F' + i, 'F' + i, 111 + i];
  // US layout: character -> [code, keyCode, needs Shift]
  const PUNCT = {
    '`': ['Backquote', 192], '~': ['Backquote', 192, 1], '-': ['Minus', 189], _: ['Minus', 189, 1], '=': ['Equal', 187], '+': ['Equal', 187, 1],
    '[': ['BracketLeft', 219], '{': ['BracketLeft', 219, 1], ']': ['BracketRight', 221], '}': ['BracketRight', 221, 1], '\\': ['Backslash', 220], '|': ['Backslash', 220, 1],
    ';': ['Semicolon', 186], ':': ['Semicolon', 186, 1], "'": ['Quote', 222], '"': ['Quote', 222, 1], ',': ['Comma', 188], '<': ['Comma', 188, 1],
    '.': ['Period', 190], '>': ['Period', 190, 1], '/': ['Slash', 191], '?': ['Slash', 191, 1], ' ': ['Space', 32],
    '!': ['Digit1', 49, 1], '@': ['Digit2', 50, 1], '#': ['Digit3', 51, 1], $: ['Digit4', 52, 1], '%': ['Digit5', 53, 1], '^': ['Digit6', 54, 1],
    '&': ['Digit7', 55, 1], '*': ['Digit8', 56, 1], '(': ['Digit9', 57, 1], ')': ['Digit0', 48, 1],
  };
  const charInfo = (ch) => {
    if (/^[a-z]$/.test(ch)) return { code: 'Key' + ch.toUpperCase(), keyCode: ch.toUpperCase().charCodeAt(0), shift: false };
    if (/^[A-Z]$/.test(ch)) return { code: 'Key' + ch, keyCode: ch.charCodeAt(0), shift: true };
    if (/^[0-9]$/.test(ch)) return { code: 'Digit' + ch, keyCode: ch.charCodeAt(0), shift: false };
    const p = PUNCT[ch]; return p ? { code: p[0], keyCode: p[1], shift: !!p[2] } : { code: '', keyCode: 0, shift: false };
  };
  const SHIFTED = { 1: '!', 2: '@', 3: '#', 4: '$', 5: '%', 6: '^', 7: '&', 8: '*', 9: '(', 0: ')', '`': '~', '-': '_', '=': '+', '[': '{', ']': '}', '\\': '|', ';': ':', "'": '"', ',': '<', '.': '>', '/': '?' };
  const mods = (list) => {
    const m = new Set((list || []).map((x) => ({ control: 'ctrl', meta: 'cmd', command: 'cmd' }[x] || x)));
    return { ctrlKey: m.has('ctrl'), shiftKey: m.has('shift'), altKey: m.has('alt'), metaKey: m.has('cmd') };
  };
  const target = () => { let el = document.activeElement || document.body; while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement; return el; };
  const editable = (el) => el && (el.tagName === 'TEXTAREA' || (el.tagName === 'INPUT' && !/^(checkbox|radio|button|submit|range|color|file)$/i.test(el.type)) || el.isContentEditable);
  // KeyboardEventInit has no keyCode/charCode in every engine, so they are defined on the event itself.
  const keyEvent = (type, info, m) => {
    const e = new KeyboardEvent(type, { key: info.key, code: info.code, bubbles: true, cancelable: true, composed: true, view: window, ...m });
    const charCode = type === 'keypress' ? info.charCode : 0;
    Object.defineProperties(e, { keyCode: { get: () => (type === 'keypress' ? charCode : info.keyCode) }, which: { get: () => (type === 'keypress' ? charCode : info.keyCode) }, charCode: { get: () => charCode } });
    return e;
  };
  const insert = (el, text) => { if (!document.execCommand('insertText', false, text) && 'value' in el) { const s = el.selectionStart ?? el.value.length; el.setRangeText(text, s, el.selectionEnd ?? s, 'end'); el.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: text })); } };

  // WebView2 refuses execCommand('copy') without a real user gesture. Do what the browser would: fire the copy/cut event
  // with a DataTransfer for the page to fill (Monaco does), then put the text on the system clipboard.
  function clipboardFallback(el, kind) {
    const dt = new DataTransfer();
    const ev = new ClipboardEvent(kind, { clipboardData: dt, bubbles: true, cancelable: true, composed: true });
    const handled = !el.dispatchEvent(ev);
    let text = handled ? dt.getData('text/plain') : String(window.getSelection() || '');
    if (!handled && 'value' in el) text = el.value.slice(el.selectionStart, el.selectionEnd);
    if (text) window.textmason.invoke('clipboard:write', text);
  }

  /** One key press: name is a Electron-style key code ('A', 'Enter', 'F12', '`', 'Space'); modifiers 'ctrl' | 'cmd' | 'shift' | 'alt'. */
  function key(name, modList) {
    const m = mods(modList);
    let info;
    if (NAMED[name]) { const [k, code, keyCode] = NAMED[name]; info = { key: k, code, keyCode, charCode: name === 'Enter' ? 13 : name === 'Space' ? 32 : 0 }; }
    else {
      const ci = charInfo(name.length === 1 ? name.toLowerCase() : name);
      let k = name.length === 1 ? name.toLowerCase() : name;
      if (m.shiftKey) k = SHIFTED[k] || k.toUpperCase();
      info = { key: k, code: ci.code, keyCode: ci.keyCode, charCode: k.length === 1 ? k.charCodeAt(0) : 0 };
    }
    const command = m.ctrlKey || m.metaKey || m.altKey;
    const el = target();
    const down = el.dispatchEvent(keyEvent('keydown', info, m));
    if (down && !command) {
      if (info.charCode && info.key !== 'Enter') { if (el.dispatchEvent(keyEvent('keypress', info, m)) && editable(el)) insert(el, info.key); }
      else if (info.key === 'Enter') { if (el.dispatchEvent(keyEvent('keypress', info, m)) && el.tagName === 'TEXTAREA') insert(el, '\n'); }
      else if (editable(el) && (info.key === 'Backspace' || info.key === 'Delete')) document.execCommand(info.key === 'Backspace' ? 'delete' : 'forwardDelete');
    } else if (down && editable(el) && (m.ctrlKey || m.metaKey) && !m.altKey) {
      const c = info.key.toLowerCase();
      if (c === 'a' && !m.shiftKey) { if (el.select) el.select(); else document.execCommand('selectAll'); }
      else if ((c === 'c' || c === 'x') && !m.shiftKey && !document.execCommand(c === 'c' ? 'copy' : 'cut')) clipboardFallback(el, c === 'c' ? 'copy' : 'cut');
      else if (c === 'v' && !m.shiftKey) document.execCommand('paste');
    }
    target().dispatchEvent(keyEvent('keyup', info, m));
    return true;
  }

  /** Types text character by character, as a user would (each character gets keydown, keypress, input and keyup). */
  function type(text) {
    for (const ch of text) {
      if (ch === '\n') { key('Enter', []); continue; }
      const ci = charInfo(ch);
      const info = { key: ch, code: ci.code, keyCode: ci.keyCode, charCode: ch.codePointAt(0) };
      const m = mods(ci.shift ? ['shift'] : []);
      const el = target();
      if (el.dispatchEvent(keyEvent('keydown', info, m)) && el.dispatchEvent(keyEvent('keypress', info, m)) && editable(el)) insert(el, ch);
      target().dispatchEvent(keyEvent('keyup', info, m));
    }
    return true;
  }

  let buttonsDown = 0;
  /** Mouse at viewport point (x, y): 'move', or 'click' with clickCount (2 = double-click). */
  function mouse(kind, x, y, modList, clickCount = 1) {
    const m = mods(modList);
    const el = document.elementFromPoint(x, y) || document.body;
    const base = { clientX: x, clientY: y, screenX: x, screenY: y, bubbles: true, cancelable: true, composed: true, view: window, ...m };
    const ptr = (type, extra) => el.dispatchEvent(new PointerEvent(type, { ...base, pointerId: 1, pointerType: 'mouse', isPrimary: true, ...extra }));
    const ms = (type, extra) => el.dispatchEvent(new MouseEvent(type, { ...base, ...extra }));
    ptr('pointermove', { buttons: buttonsDown }); ms('mousemove', { buttons: buttonsDown });
    if (kind !== 'click') return true;
    for (let i = 1; i <= clickCount; i++) {
      buttonsDown = 1;
      const pd = ptr('pointerdown', { button: 0, buttons: 1, detail: i }); const md = ms('mousedown', { button: 0, buttons: 1, detail: i });
      if (pd && md) { const f = el.closest('input, textarea, select, button, [tabindex], a[href], [contenteditable=""], [contenteditable=true]'); if (f && f !== document.activeElement) f.focus(); }
      buttonsDown = 0;
      ptr('pointerup', { button: 0, buttons: 0, detail: i }); ms('mouseup', { button: 0, buttons: 0, detail: i }); ms('click', { button: 0, buttons: 0, detail: i });
      if (i === 2) ms('dblclick', { button: 0, buttons: 0, detail: 2 });
    }
    return true;
  }

  window.__uat = { key, type, mouse };
  return true;
})();
