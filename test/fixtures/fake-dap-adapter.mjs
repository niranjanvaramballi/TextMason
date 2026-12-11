// A scripted Debug Adapter Protocol adapter for tests. stdio by default; `--server <port>` listens on TCP
// (one debug session per connection). The "program" is a list of lines; execution moves one line per step.
// `--restart` advertises the restart request. Launch arguments: program (line count), stopOnEntry, runInTerminal, startChild, failLaunch, noInitialized.
import net from 'node:net';

function session(input, output, onEnd) {
  let seq = 1; let buf = Buffer.alloc(0);
  const pendingReverse = new Map();
  const send = (m) => { const body = Buffer.from(JSON.stringify({ seq: seq++, ...m })); output.write(`Content-Length: ${body.length}\r\n\r\n`); output.write(body); };
  const event = (name, body) => send({ type: 'event', event: name, body });
  const reply = (req, body = {}, error) => send({ type: 'response', request_seq: req.seq, command: req.command, success: !error, ...(error ? { message: error, body: { error: { id: 1, format: error + ' ({cmd})', variables: { cmd: req.command } } } } : { body }) });
  const reverse = (command, args) => new Promise((resolve) => { const s = seq; pendingReverse.set(s, resolve); send({ type: 'request', command, arguments: args }); });

  const st = { lines: 5, line: 0, x: 1, bps: new Map(), launch: {}, configured: false, done: false };
  const stopAt = (line, reason) => { st.line = line; event('stopped', { reason, threadId: 1, allThreadsStopped: true }); };
  const finish = () => { if (st.done) return; st.done = true; event('output', { category: 'stdout', output: 'program finished\n' }); event('exited', { exitCode: 0 }); event('terminated', {}); };
  const runFrom = (line) => { const next = [...st.bps.keys()].filter((l) => l > line && l <= st.lines).sort((a, b) => a - b)[0]; if (next) stopAt(next, 'breakpoint'); else finish(); };
  const step = (reason) => { st.x++; if (st.line + 1 > st.lines) finish(); else stopAt(st.line + 1, reason); };

  const handlers = {
    initialize: (r) => { reply(r, { supportsConfigurationDoneRequest: true, supportsFunctionBreakpoints: true, supportsSetVariable: true, supportsConditionalBreakpoints: true, supportsRestartRequest: process.argv.includes('--restart'), exceptionBreakpointFilters: [{ filter: 'raised', label: 'Raised Exceptions' }, { filter: 'uncaught', label: 'Uncaught Exceptions', default: true }] }); },
    launch: async (r) => {
      st.launch = r.arguments; st.lines = r.arguments.lines || 5;
      if (r.arguments.failLaunch) return reply(r, {}, 'Launch failed');
      if (r.arguments.runInTerminal) { const res = await reverse('runInTerminal', { kind: r.arguments.runInTerminal, title: 'fake', cwd: process.cwd(), args: [process.execPath, '-e', 'console.log("hello from debuggee")'], env: { FAKE_DAP: '1', UNSET_ME: null } }); event('output', { category: 'console', output: `runInTerminal: ${JSON.stringify(res)}\n` }); }
      if (r.arguments.startChild) { const res = await reverse('startDebugging', { request: 'launch', configuration: { name: 'child', type: 'fake', lines: 2 } }); event('output', { category: 'console', output: `startDebugging: ${JSON.stringify(res)}\n` }); }
      if (!r.arguments.noInitialized) event('initialized', {});
      reply(r);
    },
    attach: (r) => { st.launch = r.arguments; event('initialized', {}); reply(r); },
    setBreakpoints: (r) => { const path = r.arguments.source.path; st.bps = new Map(r.arguments.breakpoints.map((b) => [b.line, b])); reply(r, { breakpoints: r.arguments.breakpoints.map((b, i) => ({ id: i + 1, verified: b.line <= st.lines, line: b.line, source: { path } })) }); event('progressStart', { progressId: 'x', title: 'ignored' }); },
    setFunctionBreakpoints: (r) => reply(r, { breakpoints: r.arguments.breakpoints.map(() => ({ verified: true })) }),
    setExceptionBreakpoints: (r) => { st.filters = r.arguments.filters; reply(r); },
    configurationDone: (r) => { st.configured = true; reply(r); if (st.launch.stopOnEntry) stopAt(1, 'entry'); else runFrom(0); },
    threads: (r) => reply(r, { threads: [{ id: 1, name: 'MainThread' }] }),
    stackTrace: (r) => reply(r, { stackFrames: [{ id: 7, name: 'main', line: st.line, column: 1, source: { path: st.launch.program, name: 'prog' } }], totalFrames: 1 }),
    scopes: (r) => reply(r, { scopes: [{ name: 'Locals', variablesReference: 100, expensive: false }] }),
    variables: (r) => reply(r, { variables: r.arguments.variablesReference === 100 ? [{ name: 'x', value: String(st.x), type: 'int', variablesReference: 0 }, { name: 'obj', value: '{a}', variablesReference: 101 }] : [{ name: 'a', value: '1', variablesReference: 0 }] }),
    evaluate: (r) => { const e = r.arguments.expression; if (e === 'boom') return reply(r, {}, 'NameError'); reply(r, { result: e === 'x' ? String(st.x) : e === 'filters' ? JSON.stringify(st.filters) : `<${e}@${r.arguments.context}>`, variablesReference: 0 }); },
    setVariable: (r) => { st.x = Number(r.arguments.value); reply(r, { value: String(st.x) }); },
    next: (r) => { reply(r); step('step'); }, stepIn: (r) => { reply(r); step('step'); }, stepOut: (r) => { reply(r); step('step'); },
    continue: (r) => { reply(r, { allThreadsContinued: true }); event('continued', { threadId: 1 }); runFrom(st.line); },
    restart: (r) => { st.x = 1; st.done = false; reply(r); runFrom(0); },
    pause: (r) => { reply(r); stopAt(st.line || 1, 'pause'); },
    source: () => { /* never answered: lets tests exercise request timeouts */ },
    disconnect: (r) => { reply(r); setTimeout(() => onEnd(), 20); },
  };
  input.on('data', (chunk) => {
    buf = Buffer.concat([buf, chunk]);
    for (;;) {
      const end = buf.indexOf('\r\n\r\n'); if (end < 0) return;
      const len = Number(/Content-Length: (\d+)/.exec(buf.slice(0, end).toString())[1]);
      if (buf.length < end + 4 + len) return;
      const msg = JSON.parse(buf.slice(end + 4, end + 4 + len).toString()); buf = buf.slice(end + 4 + len);
      if (msg.type === 'response') { pendingReverse.get(msg.request_seq)?.(msg.success ? msg.body : { error: msg.message }); continue; }
      const h = handlers[msg.command];
      if (h) h(msg); else reply(msg, {}, 'Unknown request');
    }
  });
}

const i = process.argv.indexOf('--server');
if (i > 0) {
  const srv = net.createServer((sock) => session(sock, sock, () => sock.end()));
  srv.listen(Number(process.argv[i + 1]), '127.0.0.1', () => process.stdout.write('listening\n'));
} else session(process.stdin, process.stdout, () => process.exit(0));
