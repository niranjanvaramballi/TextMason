import fs from 'node:fs';
let src = fs.readFileSync('src/main/menu.mjs', 'utf8');
src = src.replace(/^import .*electron.*$/m, "const Menu = { buildFromTemplate: (t) => t }; const app = { isPackaged: true };").replace('export function buildMenu', 'globalThis.__build = function buildMenu');
await import('data:text/javascript,' + encodeURIComponent(src));
const strip = (items) => items.map((i) => {
  if (i.type === 'separator') return { separator: true };
  const o = {};
  if (i.role) o.role = i.role;
  if (i.label) o.label = i.label;
  if (i.id) o.id = i.id;
  if (i.enabled === false) o.enabled = false;
  if (i.submenu) o.submenu = strip(i.submenu);
  return o;
});
// the recent-files submenu is dynamic: mark it so the shell fills it from the 'recent' store
const withRecent = (tree) => tree.map((i) => (i.label === 'Open Recent' ? { label: 'Open Recent', recent: true } : i.submenu ? { ...i, submenu: withRecent(i.submenu) } : i));
const tpl = globalThis.__build({ recent: ['x'], keymap: {} });
const mac = globalThis.__build({ recent: [], keymap: {} });
console.error('top-level:', tpl.map((m) => m.label || m.role).join(' | '));
fs.mkdirSync('src-tauri/data', { recursive: true });
fs.writeFileSync('src-tauri/data/menu.json', JSON.stringify(withRecent(strip(tpl)), null, 1));
