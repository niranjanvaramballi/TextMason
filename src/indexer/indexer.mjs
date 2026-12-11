// Indexer utility process entry (TA §12.3.2). Wires the engine to process.parentPort.
import * as E from './engine.mjs';

const port = process.parentPort;
const send = (msg) => port.postMessage(msg);
E.setSender(send);

// BUG-008: async operations report failures to the UI instead of failing silently (UI would wait forever)
const guard = (id, p) => Promise.resolve(p).catch((err) => send({ id, type: 'error', message: err?.message || String(err) }));

port.on('message', async (e) => {
  const m = e.data; const { id, op } = m;
  try {
    switch (op) {
      case 'search': guard(id, E.search(id, m.query)); break;
      case 'cancel': E.cancelled.add(m.target); break;
      case 'java.index': guard(id, E.indexJava(id, m)); break;
      case 'java.update': E.javaUpdate(m.file, m.text); send({ id, type: 'done' }); break;
      case 'java.resolve': send({ id, type: 'done', results: E.javaResolve(m.query), indexed: E.javaIndex.size }); break;
      case 'large.open': guard(id, E.largeOpen(id, m)); break;
      case 'large.lines': guard(id, E.largeLines(id, m)); break;
      case 'large.search': guard(id, E.largeSearch(id, m)); break;
      case 'large.close': await E.largeClose(m.doc); send({ id, type: 'done' }); break;
      default: send({ id, type: 'error', message: 'unknown op ' + op });
    }
  } catch (err) { send({ id, type: 'error', message: err.message }); }
});
