// window.textmason for the Tauri shell: the same allow-listed bridge the Electron preload exposed.
(() => {
  const T = window.__TAURI__;
  const b64 = (u8) => { let s = ''; for (let i = 0; i < u8.length; i += 0x8000) s += String.fromCharCode.apply(null, u8.subarray(i, i + 0x8000)); return btoa(s); };
  const enc = (v) => {
    if (v instanceof Uint8Array) return { __bytes: b64(v) };
    if (v instanceof ArrayBuffer) return { __bytes: b64(new Uint8Array(v)) };
    if (Array.isArray(v)) return v.map(enc);
    if (v && typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype) { const o = {}; for (const k in v) o[k] = enc(v[k]); return o; }
    return v;
  };
  const dec = (v) => {
    if (Array.isArray(v)) return v.map(dec);
    if (v && typeof v === 'object') {
      if (typeof v.__bytes === 'string') { const s = atob(v.__bytes); const u = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) u[i] = s.charCodeAt(i); return u; }
      const o = {}; for (const k in v) o[k] = dec(v[k]); return o;
    }
    return v;
  };
  const listeners = new Map();
  const fire = (channel, payload) => { for (const cb of [...(listeners.get(channel) || [])]) { try { cb(payload); } catch (e) { console.error(e); } } };
  T.event.listen('tm:event', (e) => fire(e.payload.channel, dec(e.payload.payload)));
  // Files dropped on the window arrive as paths from the shell, not as File objects.
  T.event.listen('tauri://drag-drop', (e) => { const paths = (e.payload && e.payload.paths) || []; if (paths.length) fire('open-files', paths); });
  window.textmason = {
    platform: window.__TM_PLATFORM__,
    pathForFile: () => null,
    // Windows (WebView2) and Android serve custom schemes as http://<scheme>.localhost/
    previewBase: (token) => (window.__TM_PLATFORM__ === 'win32' ? `http://textmason-preview.localhost/${token}/` : `textmason-preview://${token}/`),
    invoke(channel, ...args) {
      return T.core.invoke('tm_invoke', { channel, args: args.map(enc) }).then(dec, (e) => { throw new Error(typeof e === 'string' ? e : (e && e.message) || String(e)); });
    },
    on(channel, cb) {
      let set = listeners.get(channel); if (!set) listeners.set(channel, (set = new Set()));
      set.add(cb);
      return () => set.delete(cb);
    },
  };
})();
