// Shared renderer state and a tiny event emitter.
export const state = {
  settings: {}, info: null, folder: null, blockSelect: false, overtype: false, syncScroll: false,
  zoom: 0, recording: false, javaIndexed: 0, javaIndexing: false, pendingChord: null,
};
const handlers = new Map();
export const emitter = {
  on(ev, fn) { if (!handlers.has(ev)) handlers.set(ev, new Set()); handlers.get(ev).add(fn); return () => handlers.get(ev).delete(fn); },
  emit(ev, ...args) { for (const fn of handlers.get(ev) || []) { try { fn(...args); } catch (e) { console.error(`[${ev}]`, e); } } },
};
