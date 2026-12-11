// Helper programs Git starts while TextMason runs a Git operation. The same code runs two ways:
// - inside the TextMason executable, started with one of the switches below (main.mjs handles them before any
//   other startup work and exits), which is what installed builds use;
// - as a plain Node script (`node askpass-helper.cjs <switch> …`), used by the tests.
//   --textmason-askpass <prompt>        GIT_ASKPASS / SSH_ASKPASS: ask TextMason, print the answer
//   --textmason-seq-editor <file>       GIT_SEQUENCE_EDITOR: replace the rebase todo with TextMason's plan
//   --textmason-msg-editor <file>       GIT_EDITOR during an interactive rebase: apply reworded messages
// Arguments and environment are untrusted input: nothing is evaluated, the socket token is checked by the
// server, and the editors only write files inside the repository's .git folder.
const fs = require('node:fs');
const net = require('node:net');
const path = require('node:path');

const SWITCHES = ['--textmason-askpass', '--textmason-seq-editor', '--textmason-msg-editor'];

/**
 * The helper switch and its arguments in argv, or null when TextMason starts normally. On Windows an installed
 * build is GIT_ASKPASS itself (no cmd.exe wrapper): then the environment says so and the prompt is the only argument.
 */
function helperRequest(argv, env = {}) {
  const i = argv.findIndex((a) => SWITCHES.includes(a));
  if (i >= 0) return { mode: argv[i], args: argv.slice(i + 1) };
  return env.TEXTMASON_GIT_HELPER === 'askpass' && argv.length === 2 ? { mode: '--textmason-askpass', args: [argv[1]] } : null;
}

function ask(prompt, env, out) {
  const { TEXTMASON_ASKPASS_PIPE: pipe, TEXTMASON_ASKPASS_TOKEN: token } = env;
  if (!pipe || !/^[0-9a-f]{48}$/.test(token || '')) return Promise.resolve(1);
  return new Promise((resolve) => {
    const sock = net.connect(pipe); let buf = ''; let done = false;
    const finish = (code) => { if (!done) { done = true; sock.destroy(); resolve(code); } };
    sock.setTimeout(Number(env.TEXTMASON_ASKPASS_TIMEOUT) || 300000, () => finish(1));
    sock.on('error', () => finish(1));
    sock.on('close', () => finish(1));
    sock.on('connect', () => sock.write(JSON.stringify({ token, prompt: String(prompt).slice(0, 4096) }) + '\n'));
    sock.on('data', (d) => {
      buf += d; const nl = buf.indexOf('\n'); if (nl < 0) { if (buf.length > 65536) finish(1); return; }
      let reply = null; try { reply = JSON.parse(buf.slice(0, nl)); } catch { /* not an answer */ }
      if (typeof reply?.answer !== 'string') return finish(1);
      out(reply.answer.replace(/[\r\n]/g, '') + '\n'); finish(0);
    });
  });
}

/** `file` must be inside the repository's git directory (Git passes .git/rebase-merge/git-rebase-todo, .git/COMMIT_EDITMSG). */
function insideGitDir(file, env) {
  const dir = env.TEXTMASON_GIT_DIR; if (!dir || !file) return false;
  const rel = path.relative(path.resolve(dir), path.resolve(file));
  return !!rel && !rel.startsWith('..') && !path.isAbsolute(rel);
}

function sequenceEditor(file, env) {
  if (!insideGitDir(file, env) || path.basename(file) !== 'git-rebase-todo') return 1;
  fs.writeFileSync(file, fs.readFileSync(env.TEXTMASON_REBASE_TODO, 'utf8'));
  return 0;
}

function messageEditor(file, env) {
  if (!insideGitDir(file, env)) return 1;
  const messages = JSON.parse(fs.readFileSync(env.TEXTMASON_REBASE_MESSAGES, 'utf8'));
  let done = '';
  try { done = fs.readFileSync(path.join(env.TEXTMASON_GIT_DIR, 'rebase-merge', 'done'), 'utf8'); } catch { return 0; }
  const m = done.trim().split('\n').pop().match(/^(?:reword|r) ([0-9a-f]{7,40})/);
  const key = m && Object.keys(messages).find((h) => h.startsWith(m[1]) || m[1].startsWith(h));
  if (key && typeof messages[key] === 'string') fs.writeFileSync(file, messages[key] + '\n');
  return 0;
}

/** Runs one helper request; resolves with the process exit code. */
async function runGitHelper({ mode, args }, env, out) {
  try {
    if (mode === '--textmason-askpass') return await ask(args.join(' '), env, out);
    if (mode === '--textmason-seq-editor') return sequenceEditor(args[0], env);
    if (mode === '--textmason-msg-editor') return messageEditor(args[0], env);
    return 1;
  } catch (e) {
    process.stderr.write(`TextMason Git helper: ${e.message}\n`); return 1;
  }
}

module.exports = { helperRequest, runGitHelper, SWITCHES };

if (require.main === module && path.resolve(process.argv[1] || '') === __filename) {
  runGitHelper({ mode: null, args: [], ...helperRequest(process.argv.slice(2)) }, process.env, (s) => fs.writeSync(1, s)).then((code) => process.exit(code));
}
