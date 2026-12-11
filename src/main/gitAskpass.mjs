// Credential prompts for Git (GIT_ASKPASS / SSH_ASKPASS) and the helper environment for interactive rebase.
// Git runs askpass-helper.cjs, which connects to a private local socket (named pipe on Windows) and sends the
// prompt with a token that is only valid while the Git operation that received it is running. The renderer
// shows an input box; answers are passed straight through and never stored.
import net from 'node:net';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { fileURLToPath } from 'node:url';

const HELPER = path.join(path.dirname(fileURLToPath(import.meta.url)), 'askpass-helper.cjs');
// every prompt is masked unless it clearly asks for a user name
const USERNAME = /^\s*(username|user name|login)\b/i;

/**
 * launch: the command that starts the helper, before its switch. Installed builds pass [TextMason executable]
 * (main.mjs handles the switch); the default runs askpass-helper.cjs with the current Node binary (tests).
 */
export function createAskpass({ emit, timeoutMs = 120000, platform = process.platform, launch = [process.execPath, HELPER], tmp = os.tmpdir(), pipe: pipePath = null } = {}) {
  const tokens = new Set(); const pending = new Map(); let seq = 0;
  let server = null; let ready = null; let dir = null; let pipe = null; let wrapper = null;
  const fwd = (p) => (platform === 'win32' ? p.replace(/\\/g, '/') : p);
  // An installed Windows build is its own askpass program: Git starts TextMason.exe with the prompt as the only
  // argument and no cmd.exe wrapper re-parses it (main.mjs recognises TEXTMASON_GIT_HELPER=askpass).
  const direct = platform === 'win32' && launch.length === 1;
  const reset = () => { server?.close(); if (dir) fs.rmSync(dir, { recursive: true, force: true }); server = null; ready = null; dir = null; };
  const intact = () => (direct || fs.existsSync(wrapper)) && (platform === 'win32' || pipePath || fs.existsSync(pipe));

  function start() {
    if (ready && intact()) return ready;
    if (ready) reset(); // the temp folder was cleaned up underneath us
    dir = fs.mkdtempSync(path.join(tmp, 'textmason-git-'));
    pipe = pipePath || (platform === 'win32' ? `\\\\.\\pipe\\textmason-askpass-${crypto.randomBytes(8).toString('hex')}` : path.join(dir, 'askpass.sock'));
    wrapper = direct ? launch[0] : path.join(dir, platform === 'win32' ? 'askpass.cmd' : 'askpass.sh');
    if (!direct) {
      fs.writeFileSync(wrapper, platform === 'win32'
        ? `@echo off\r\n${launch.map((a) => `"${a}"`).join(' ')} --textmason-askpass %1\r\n` // development builds only
        : `#!/bin/sh\nexec ${launch.map((a) => `'${a.replace(/'/g, "'\\''")}'`).join(' ')} --textmason-askpass "$@"\n`, { mode: 0o700 });
    }
    server = net.createServer((sock) => {
      let buf = '';
      sock.setEncoding('utf8');
      sock.on('error', () => {});
      sock.on('data', (d) => {
        buf += d; const nl = buf.indexOf('\n'); if (nl < 0) { if (buf.length > 65536) sock.destroy(); return; }
        let msg = null; try { msg = JSON.parse(buf.slice(0, nl)); } catch { /* answered as refused below */ }
        if (!msg || !tokens.has(msg.token)) { sock.end(JSON.stringify({ refused: true }) + '\n'); return; }
        prompt(String(msg.prompt || ''), msg.token).then((answer) => sock.end(JSON.stringify({ answer }) + '\n'));
      });
    });
    ready = new Promise((resolve, reject) => { server.once('error', reject); server.listen(pipe, () => resolve()); });
    ready.catch(() => reset());
    return ready;
  }

  /** Ask the renderer; resolves with the answer, or null on cancel or timeout. */
  function prompt(text, token) {
    const id = ++seq;
    return new Promise((resolve) => {
      const timer = setTimeout(() => finish(null), timeoutMs);
      const finish = (v) => { clearTimeout(timer); pending.delete(id); resolve(v); };
      pending.set(id, Object.assign(finish, { token }));
      emit('git:askpass', { id, prompt: text, secret: !USERNAME.test(text) });
    });
  }

  return {
    /** Environment for one Git process; call release() when it exits. */
    async env({ rebaseTodo = null, messagesFile = null, gitDir = null } = {}) {
      await start();
      const token = crypto.randomBytes(24).toString('hex'); tokens.add(token);
      const env = { GIT_ASKPASS: wrapper, SSH_ASKPASS: wrapper, SSH_ASKPASS_REQUIRE: 'force', TEXTMASON_ASKPASS_PIPE: pipe, TEXTMASON_ASKPASS_TOKEN: token, TEXTMASON_ASKPASS_TIMEOUT: String(timeoutMs + 5000), ...(direct ? { TEXTMASON_GIT_HELPER: 'askpass' } : {}) };
      if (!process.env.DISPLAY && platform === 'linux') env.DISPLAY = ':0'; // older OpenSSH ignores SSH_ASKPASS without it
      const cmd = launch.map((a) => `"${fwd(a).replace(/["\\$`]/g, '\\$&')}"`).join(' '); const files = []; // Git runs editors through sh
      if (rebaseTodo != null || messagesFile) env.TEXTMASON_GIT_DIR = gitDir;
      if (rebaseTodo != null) {
        const todo = path.join(dir, `todo-${token.slice(0, 12)}.txt`); fs.writeFileSync(todo, rebaseTodo, { mode: 0o600 }); files.push(todo);
        Object.assign(env, { GIT_SEQUENCE_EDITOR: `${cmd} --textmason-seq-editor`, TEXTMASON_REBASE_TODO: todo });
      }
      if (messagesFile) Object.assign(env, { GIT_EDITOR: `${cmd} --textmason-msg-editor`, TEXTMASON_REBASE_MESSAGES: messagesFile });
      const release = () => {
        tokens.delete(token);
        for (const f of pending.values()) if (f.token === token) f(null); // the Git process is gone: close its prompts
        for (const f of files) fs.rmSync(f, { force: true });
      };
      return { env, release };
    },
    reply(id, answer) { const f = pending.get(Number(id)); if (!f) return false; f(typeof answer === 'string' ? answer : null); return true; },
    dispose() { for (const f of pending.values()) f(null); tokens.clear(); reset(); },
    get pipe() { return pipe; },
  };
}
