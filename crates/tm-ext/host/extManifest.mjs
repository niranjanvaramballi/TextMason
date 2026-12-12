// Extension manifests (package.json): validation, semver ranges, activation events, contribution merging.
// Pure logic shared by the main process and tests.

export const PERMISSIONS = {
  'workspace.read': 'Read files in the open workspace folder through the TextMason API',
  'workspace.write': 'Create and change files in the open workspace folder through the TextMason API',
  'process.spawn': 'Start other programs (child processes)',
  network: 'Connect to the network',
  clipboard: 'Read and write the clipboard through the TextMason API',
};
/** Built-in commands any extension may run with executeCommand or attach to a status bar item: they only
 * change the open document or the view, never files, processes or settings. */
export const BUILTIN_COMMAND_ALLOWLIST = new Set([
  'edit.undo', 'edit.redo', 'edit.selectAll', 'actions.find', 'nav.gotoLine',
  'editor.action.commentLine', 'editor.action.blockComment', 'editor.action.formatDocument', 'editor.action.triggerSuggest', 'editor.action.indentLines', 'editor.action.outdentLines',
  'text.upper', 'text.lower', 'text.title', 'text.sortAsc', 'text.sortDesc', 'text.trimTrailing',
  'workbench.commandPalette', 'view.explorer', 'view.search', 'view.outline', 'view.extensions',
]);
export const SETTING_TYPES = ['string', 'number', 'boolean', 'array', 'object'];
export const GRAMMAR_FORMATS = ['monarch', 'udl'];
export const MENU_LOCATIONS = ['editor/context', 'commandPalette'];

// ---- semver
const SEMVER = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/;
export function parseSemver(v) {
  const m = SEMVER.exec(String(v ?? '').trim());
  return m ? { major: +m[1], minor: +m[2], patch: +m[3], pre: m[4] ? m[4].split('.') : [] } : null;
}
function comparePre(a, b) {
  if (!a.length || !b.length) return a.length === b.length ? 0 : a.length ? -1 : 1; // a release sorts after its pre-releases
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    if (a[i] === undefined) return -1; if (b[i] === undefined) return 1;
    const na = /^\d+$/.test(a[i]), nb = /^\d+$/.test(b[i]);
    if (na && nb && +a[i] !== +b[i]) return +a[i] < +b[i] ? -1 : 1;
    if (na !== nb) return na ? -1 : 1;
    if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
  }
  return 0;
}
export function compareSemver(a, b) {
  const x = typeof a === 'string' ? parseSemver(a) : a; const y = typeof b === 'string' ? parseSemver(b) : b;
  if (!x || !y) throw new Error(`invalid version: ${!x ? a : b}`);
  for (const k of ['major', 'minor', 'patch']) if (x[k] !== y[k]) return x[k] < y[k] ? -1 : 1;
  return comparePre(x.pre, y.pre);
}

const PARTIAL = /^v?(\d+|[xX*])(?:\.(\d+|[xX*]))?(?:\.(\d+|[xX*]))?(?:-([0-9A-Za-z.-]+))?$/;
const wild = (s) => s === undefined || /^[xX*]$/.test(s);
const ver = (major, minor, patch, pre = []) => ({ major, minor, patch, pre });
// One range token -> list of [op, version]; null when the token is not understood.
function comparators(token) {
  if (token === '*' || /^[xX]$/.test(token)) return [];
  const m = /^(\^|~|>=|<=|>|<|=)?(.*)$/.exec(token); const op = m[1] || ''; const p = PARTIAL.exec(m[2]);
  if (!p) return null;
  const [maj, min, pat] = [p[1], p[2], p[3]].map((s) => (wild(s) ? null : +s)); const pre = p[4] ? p[4].split('.') : [];
  if (maj === null) return op === '<' || op === '>' ? [['<', ver(0, 0, 0)]] : [];
  const lo = ver(maj, min ?? 0, pat ?? 0, pre);
  const upperOf = () => (min === null ? ver(maj + 1, 0, 0) : pat === null ? ver(maj, min + 1, 0) : null);
  if (op === '^') return [['>=', lo], ['<', maj > 0 || min === null ? ver(maj + 1, 0, 0) : min > 0 || pat === null ? ver(0, min + 1, 0) : ver(0, 0, pat + 1)]];
  if (op === '~') return [['>=', lo], ['<', min === null ? ver(maj + 1, 0, 0) : ver(maj, min + 1, 0)]];
  const upper = upperOf();
  if (op === '' || op === '=') return upper ? [['>=', lo], ['<', upper]] : [['=', lo]];
  if (op === '>') return upper ? [['>=', upper]] : [['>', lo]];
  if (op === '<=') return upper ? [['<', upper]] : [['<=', lo]];
  return [[op, lo]];
}
export function parseRange(range) {
  if (typeof range !== 'string' || !range.trim()) return null;
  const sets = [];
  for (const part of range.split('||')) {
    const tokens = part.trim().replace(/(\^|~|>=|<=|>|<|=)\s+/g, '$1').split(/\s+/).filter(Boolean);
    const set = [];
    for (const t of tokens.length ? tokens : ['*']) { const c = comparators(t); if (!c) return null; set.push(...c); }
    sets.push(set);
  }
  return sets;
}
const TEST = { '>=': (c) => c >= 0, '<=': (c) => c <= 0, '>': (c) => c > 0, '<': (c) => c < 0, '=': (c) => c === 0 };
export function satisfies(version, range) {
  const v = parseSemver(version); const sets = parseRange(range);
  if (!v || !sets) return false;
  return sets.some((set) => set.every(([op, w]) => TEST[op](compareSemver(v, w))));
}

// ---- activation events
const ACTIVATION = /^(onStartup|onCommand:[\w.-]+|onLanguage:[\w.+-]+|workspaceContains:.+)$/;
export const isActivationEvent = (e) => typeof e === 'string' && ACTIVATION.test(e);
/** Does an extension with these activation events activate for the trigger event (e.g. "onCommand:x.y")? */
export const activatesOn = (events, trigger) => (events || []).includes(trigger);
export const workspaceGlobs = (events) => (events || []).filter((e) => e.startsWith('workspaceContains:')).map((e) => e.slice('workspaceContains:'.length));

export function globToRegExp(glob, { nocase = false } = {}) {
  let re = ''; let inBrace = false;
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === '*' && glob[i + 1] === '*') { i++; if (glob[i + 1] === '/') { i++; re += '(?:.*/)?'; } else re += '.*'; }
    else if (c === '*') re += '[^/]*';
    else if (c === '?') re += '[^/]';
    else if (c === '{') { inBrace = true; re += '(?:'; }
    else if (c === '}' && inBrace) { inBrace = false; re += ')'; }
    else if (c === ',' && inBrace) re += '|';
    else re += c.replace(/[.+^$()|[\]\\]/g, '\\$&');
  }
  return new RegExp('^' + re + '$', nocase ? 'i' : '');
}
/** First workspace-relative path (forward slashes) matching any glob, or null. */
export function matchWorkspace(globs, relPaths, opts) {
  const res = globs.map((g) => globToRegExp(g, opts));
  return relPaths.find((p) => res.some((r) => r.test(p))) ?? null;
}

// ---- manifest validation
const NAME = /^[a-z0-9][a-z0-9-]*$/;
const COMMAND_ID = /^[\w-]+(\.[\w-]+)+$/;
const isStr = (v) => typeof v === 'string' && v.length > 0;
const relPathOk = (p) => isStr(p) && !/^([\\/]|[A-Za-z]:)/.test(p) && !p.split(/[\\/]/).includes('..');
const typeOf = (v) => (Array.isArray(v) ? 'array' : v === null ? 'null' : typeof v);

/**
 * Validate a parsed package.json. Returns { errors, warnings, manifest } where manifest is normalised
 * (all contribution arrays present, implied onCommand events added). `errors` non-empty means "do not install".
 */
export function validateManifest(pkg, { appVersion } = {}) {
  const errors = []; const warnings = [];
  if (!pkg || typeof pkg !== 'object' || Array.isArray(pkg)) return { errors: ['package.json must contain a JSON object'], warnings, manifest: null };
  const err = (m) => errors.push(m);
  if (!NAME.test(pkg.name || '')) err('name must be lower-case letters, digits and dashes');
  if (!NAME.test(pkg.publisher || '')) err('publisher must be lower-case letters, digits and dashes');
  if (!parseSemver(pkg.version)) err('version must be a semantic version such as 1.0.0');
  if (pkg.displayName !== undefined && typeof pkg.displayName !== 'string') err('displayName must be a string');
  if (pkg.description !== undefined && typeof pkg.description !== 'string') err('description must be a string');
  if (pkg.main !== undefined && !relPathOk(pkg.main)) err('main must be a relative path inside the extension');
  const range = pkg.engines?.textmason;
  if (!isStr(range) || !parseRange(range)) err('engines.textmason must be a version range such as ^0.1.0');
  else if (appVersion && !satisfies(appVersion, range)) err(`requires TextMason ${range} (this is ${appVersion})`);

  const events = pkg.activationEvents ?? [];
  if (!Array.isArray(events)) err('activationEvents must be an array');
  else for (const e of events) if (!isActivationEvent(e)) err(`unknown activation event: ${e}`);
  const permissions = pkg.permissions ?? [];
  if (!Array.isArray(permissions)) err('permissions must be an array');
  else for (const p of permissions) if (!(p in PERMISSIONS)) err(`unknown permission: ${p}`);

  const c = pkg.contributes ?? {};
  if (typeof c !== 'object' || Array.isArray(c)) err('contributes must be an object');
  const list = (key) => { const v = c[key] ?? []; if (!Array.isArray(v)) { err(`contributes.${key} must be an array`); return []; } return v; };
  const commands = list('commands').filter((x, i) => {
    if (!COMMAND_ID.test(x?.id || '')) { err(`contributes.commands[${i}].id must be a dotted identifier such as publisher.doThing`); return false; }
    if (!isStr(x.title)) { err(`contributes.commands[${i}].title is required`); return false; }
    return true;
  }).map((x) => ({ id: x.id, title: x.title, category: typeof x.category === 'string' ? x.category : '' }));
  const commandIds = new Set(commands.map((x) => x.id));

  const menus = {}; const rawMenus = c.menus ?? {};
  if (typeof rawMenus !== 'object' || Array.isArray(rawMenus)) err('contributes.menus must be an object');
  else for (const [loc, items] of Object.entries(rawMenus)) {
    if (!MENU_LOCATIONS.includes(loc)) { warnings.push(`menu location ${loc} is not supported`); continue; }
    if (!Array.isArray(items)) { err(`contributes.menus.${loc} must be an array`); continue; }
    menus[loc] = items.filter((m) => { const ok = commandIds.has(m?.command); if (!ok) err(`menu item in ${loc} refers to undeclared command ${m?.command}`); return ok; })
      .map((m) => ({ command: m.command, group: typeof m.group === 'string' ? m.group : 'extensions', hidden: m.hidden === true }));
  }
  const keybindings = list('keybindings').filter((k, i) => {
    const ok = isStr(k?.key) && commandIds.has(k.command); if (!ok) err(`contributes.keybindings[${i}] needs a key and a declared command`); return ok;
  }).map((k) => ({ command: k.command, key: k.key, mac: isStr(k.mac) ? k.mac : undefined }));
  const languages = list('languages').filter((l, i) => {
    if (!/^[\w.+-]+$/.test(l?.id || '')) { err(`contributes.languages[${i}].id is invalid`); return false; }
    if (l.extensions !== undefined && !(Array.isArray(l.extensions) && l.extensions.every((e) => /^\.[^\\/]+$/.test(e)))) { err(`contributes.languages[${i}].extensions must look like [".ext"]`); return false; }
    if (l.configuration !== undefined && !relPathOk(l.configuration)) { err(`contributes.languages[${i}].configuration must be a relative path`); return false; }
    return true;
  }).map((l) => ({ id: l.id, extensions: l.extensions || [], aliases: Array.isArray(l.aliases) ? l.aliases.filter(isStr) : [], filenames: Array.isArray(l.filenames) ? l.filenames.filter(isStr) : [], configuration: l.configuration }));
  const grammars = list('grammars').filter((g, i) => {
    const ok = isStr(g?.language) && GRAMMAR_FORMATS.includes(g.format) && relPathOk(g.path);
    if (!ok) err(`contributes.grammars[${i}] needs language, format (${GRAMMAR_FORMATS.join(' | ')}) and a relative path`); return ok;
  }).map((g) => ({ language: g.language, format: g.format, path: g.path }));
  const snippets = list('snippets').filter((s, i) => { const ok = isStr(s?.language) && relPathOk(s.path); if (!ok) err(`contributes.snippets[${i}] needs language and a relative path`); return ok; })
    .map((s) => ({ language: s.language, path: s.path }));
  const themes = list('themes').filter((t, i) => { const ok = /^[\w-]+$/.test(t?.id || '') && relPathOk(t.path); if (!ok) err(`contributes.themes[${i}] needs an id (letters, digits, dashes) and a relative path`); return ok; })
    .map((t) => ({ id: t.id, label: isStr(t.label) ? t.label : t.id, path: t.path }));
  const settings = list('settings').filter((s, i) => {
    if (!/^[\w-]+(\.[\w-]+)+$/.test(s?.key || '')) { err(`contributes.settings[${i}].key must be dotted, e.g. ${pkg.name || 'myext'}.option`); return false; }
    if (!SETTING_TYPES.includes(s.type)) { err(`contributes.settings[${i}].type must be one of ${SETTING_TYPES.join(', ')}`); return false; }
    if (s.default !== undefined && typeOf(s.default) !== s.type) { err(`contributes.settings[${i}].default must be a ${s.type}`); return false; }
    return true;
  }).map((s) => ({ key: s.key, type: s.type, default: s.default, description: typeof s.description === 'string' ? s.description : '' }));

  const activationEvents = Array.isArray(events) ? [...events.filter(isActivationEvent)] : [];
  if (pkg.main) for (const cmd of commands) if (!activationEvents.includes('onCommand:' + cmd.id)) activationEvents.push('onCommand:' + cmd.id);
  if (pkg.main && !activationEvents.length) warnings.push('main is set but no activation event will ever run it');
  if (!pkg.main && events.length) warnings.push('activationEvents are ignored without main');

  if (errors.length) return { errors, warnings, manifest: null };
  return {
    errors, warnings,
    manifest: {
      id: `${pkg.publisher}.${pkg.name}`, name: pkg.name, publisher: pkg.publisher, version: pkg.version,
      displayName: pkg.displayName || pkg.name, description: pkg.description || '', main: pkg.main || null,
      engine: range, activationEvents: pkg.main ? activationEvents : [], permissions: [...new Set(permissions)],
      contributes: { commands, menus, keybindings, languages, grammars, snippets, themes, settings },
    },
  };
}

/**
 * Merge the contributions of enabled extensions. Earlier extensions win on conflicts (command ids,
 * keys, theme ids, setting keys); every conflict is reported. Languages with the same id are merged.
 */
export function mergeContributions(exts, { builtinCommands = [] } = {}) {
  const out = { commands: [], menus: { 'editor/context': [], commandPalette: [] }, keybindings: [], languages: [], grammars: [], snippets: [], themes: [], settings: [], conflicts: [] };
  const owner = { command: new Map(builtinCommands.map((id) => [id, 'TextMason'])), key: new Map(), theme: new Map(), setting: new Map() };
  const claim = (kind, key, ext) => { const prev = owner[kind].get(key); if (prev) { out.conflicts.push(`${ext}: ${kind} "${key}" is already provided by ${prev}`); return false; } owner[kind].set(key, ext); return true; };
  const langs = new Map();
  for (const { manifest: m } of exts) {
    const c = m.contributes; const ext = m.id;
    const ownCommands = new Set();
    for (const cmd of c.commands) if (claim('command', cmd.id, ext)) { out.commands.push({ ...cmd, extension: ext }); ownCommands.add(cmd.id); }
    for (const [loc, items] of Object.entries(c.menus)) for (const it of items) if (ownCommands.has(it.command)) out.menus[loc].push({ ...it, extension: ext });
    for (const k of c.keybindings) if (ownCommands.has(k.command) && claim('key', k.key.toLowerCase(), ext)) out.keybindings.push({ ...k, extension: ext });
    for (const l of c.languages) {
      const cur = langs.get(l.id);
      if (cur) { cur.extensions = [...new Set([...cur.extensions, ...l.extensions])]; cur.aliases = [...new Set([...cur.aliases, ...l.aliases])]; cur.filenames = [...new Set([...cur.filenames, ...l.filenames])]; cur.configuration ??= l.configuration && { extension: ext, path: l.configuration }; }
      else langs.set(l.id, { ...l, configuration: l.configuration && { extension: ext, path: l.configuration }, extension: ext });
    }
    for (const g of c.grammars) {
      if (out.grammars.some((x) => x.language === g.language)) out.conflicts.push(`${ext}: grammar for "${g.language}" is already provided by ${out.grammars.find((x) => x.language === g.language).extension}`);
      else out.grammars.push({ ...g, extension: ext });
    }
    for (const s of c.snippets) out.snippets.push({ ...s, extension: ext });
    for (const t of c.themes) if (claim('theme', t.id, ext)) out.themes.push({ ...t, extension: ext });
    for (const s of c.settings) if (claim('setting', s.key, ext)) out.settings.push({ ...s, extension: ext });
  }
  out.languages = [...langs.values()];
  return out;
}
