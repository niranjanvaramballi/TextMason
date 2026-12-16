// Entry point of the extension host process started by TextMason: newline-delimited JSON over stdin/stdout.
// The protocol is the one extHost.mjs speaks (see createHost); only the transport differs from Electron's utilityProcess.
import { createHost } from './extHost.mjs';

const exit = process.exit.bind(process); // installGuards() replaces process.exit for extensions
const write = process.stdout.write.bind(process.stdout);
// stdout carries the protocol: whatever an extension prints with console.log goes to stderr instead
process.stdout.write = (...args) => process.stderr.write(...args);

const host = createHost({ send: (m) => write(JSON.stringify(m) + '\n') });
host.installGuards();
process.on('uncaughtException', host.onUncaught);
process.on('unhandledRejection', host.onUncaught);

let buffered = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buffered += chunk;
  let nl;
  while ((nl = buffered.indexOf('\n')) >= 0) {
    const line = buffered.slice(0, nl); buffered = buffered.slice(nl + 1);
    if (!line) continue;
    let message;
    try { message = JSON.parse(line); } catch { continue; }
    host.onMessage(message).catch(host.onUncaught);
  }
});
// TextMason closed our stdin (it quit or restarts the host): nothing left to serve
process.stdin.on('end', () => exit(0));
