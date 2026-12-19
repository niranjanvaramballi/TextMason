/* Token minimizer engine. Works in the browser (window.TM) and in Node (module.exports). */
(function (root) {
'use strict';

/* ---------- string and comment helpers ---------- */
const DQ = { o: '"', c: '"', esc: '\\' };
const DQM = { o: '"', c: '"', esc: '\\', ml: true };
const SQ = { o: "'", c: "'", esc: '\\' };
const SQM = { o: "'", c: "'", esc: '\\', ml: true };
const BT = { o: '`', c: '`', esc: '\\', ml: true };
const TRI = q => ({ o: q + q + q, c: q + q + q, esc: '\\', ml: true });
const DBL = q => ({ o: q, c: q, esc: null, dbl: true, ml: true });
const CHAR = re => ({ re, whole: true, pw: true });
const HEREDOC = re => ({ re, ws: true, ml: true, esc: null,
  close: m => new RegExp('\\n[ \\t]*' + m[m.length - 1] + '(?=[;,)\\s]|$)', 'g') });
const SLASH = { m: '//', no: /:/ };
const CBLOCK = { o: '/*', c: '*/' };
const HASH_WS = { m: '#', ws: true };

/* YAML block scalar ( key: |  ) — runs until a line indented no deeper than its parent */
const yamlBlock = {
  re: /[|>][-+]?\d*[ \t]*(?=\n)/y,
  end(src, j, i) {
    const ls = src.lastIndexOf('\n', i - 1) + 1;
    const parent = src.slice(ls).match(/^ */)[0].length;
    let p = j;
    while (p < src.length) {
      const nl = src.indexOf('\n', p + 1);
      const next = nl < 0 ? src.length : nl;
      const line = src.slice(p + 1, next);
      if (line.trim() && line.match(/^ */)[0].length <= parent) return p;
      p = next;
      if (nl < 0) break;
    }
    return src.length;
  }
};

/* ---------- language table ---------- */
const SPECS = {
  c:      { name: 'C / C++ / Java / JavaScript / TypeScript / C# / Go / Dart / JSONC', group: 'C family',
            line: [SLASH], block: [CBLOCK], regex: true,
            str: [{ re: /R"([^(\s"\\]{0,16})\(/y, pw: true, ml: true, esc: null, close: m => ')' + m[1] + '"' },
                  { o: '$@"', c: '"', esc: null, dbl: true, ml: true }, { o: '@$"', c: '"', esc: null, dbl: true, ml: true },
                  { o: '@"', c: '"', esc: null, dbl: true, ml: true }, { re: /"{3,}/y, ml: true, esc: null, close: m => m[0] },
                  BT, DQ, SQ] },
  rust:   { name: 'Rust / Swift / Kotlin / Scala / Groovy', group: 'C family',
            line: [SLASH], block: [{ o: '/*', c: '*/', nest: true }],
            str: [{ re: /b?r(#*)"/y, pw: true, ml: true, esc: null, close: m => '"' + m[1] },
                  { re: /(#+)"/y, ml: true, esc: null, close: m => '"' + m[1] },
                  TRI('"'), DQM, CHAR(/'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'/y)] },
  php:    { name: 'PHP', group: 'C family',
            line: [SLASH, { m: '#', nx: /\[/ }], block: [CBLOCK],
            str: [HEREDOC(/<<<[ \t]*['"]?(\w+)['"]?(?=\n)/y), DQM, SQM, BT] },
  css:    { name: 'CSS', group: 'Web', block: [CBLOCK], str: [DQ, SQ] },
  scss:   { name: 'SCSS / Less / Sass', group: 'Web', line: [{ m: '//', no: /[:(]/ }], block: [CBLOCK], str: [DQ, SQ] },
  html:   { name: 'HTML / XML / Vue / Svelte / Markdown', group: 'Web', html: true },
  py:     { name: 'Python', group: 'Scripting', line: [{ m: '#' }], sens: 'levels',
            str: [{ ...TRI('"'), doc: true }, { ...TRI("'"), doc: true }, DQ, SQ] },
  sh:     { name: 'Shell / Bash / Zsh / Perl / R / Elixir / TOML / Dockerfile / GraphQL', group: 'Scripting',
            line: [HASH_WS],
            str: [HEREDOC(/<<-?[ \t]*(['"]?)(\w+)\1/y), TRI('"'), TRI("'"), DQM, { o: "'", c: "'", esc: null, ml: true }] },
  ps:     { name: 'PowerShell', group: 'Scripting', line: [HASH_WS], block: [{ o: '<#', c: '#>' }],
            str: [{ o: '@"', c: '\n"@', esc: null, ml: true }, { o: "@'", c: "\n'@", esc: null, ml: true },
                  { o: '"', c: '"', esc: '`', dbl: true, ml: true }, DBL("'")] },
  bat:    { name: 'Batch / CMD', group: 'Scripting',
            line: [{ m: '@REM', ci: true, ls: true, wsAfter: true }, { m: 'REM', ci: true, ls: true, wsAfter: true }, { m: '::', ls: true }] },
  ruby:   { name: 'Ruby / Crystal', group: 'Scripting', line: [HASH_WS], block: [{ o: '=begin', c: '\n=end', ls: true }],
            str: [HEREDOC(/<<[~-]?(['"]?)([A-Z_]\w*)\1/y), DQM, SQM] },
  lua:    { name: 'Lua / Luau', group: 'Scripting', line: [{ m: '--' }], block: [{ re: /--\[(=*)\[/y, close: m => ']' + m[1] + ']' }],
            str: [{ re: /\[(=*)\[/y, ml: true, esc: null, close: m => ']' + m[1] + ']' }, DQ, SQ] },
  julia:  { name: 'Julia', group: 'Scripting', line: [{ m: '#' }], block: [{ o: '#=', c: '=#', nest: true }],
            str: [TRI('"'), DQM, CHAR(/'(?:\\.[^']{0,7}|[^\\'\n])'/y)] },
  nim:    { name: 'Nim', group: 'Scripting', line: [{ m: '#' }], block: [{ o: '#[', c: ']#', nest: true }], sens: 'levels',
            str: [TRI('"'), DQ, CHAR(/'(?:\\.|[^\\'\n])'/y)] },
  coffee: { name: 'CoffeeScript', group: 'Scripting', line: [{ m: '#' }], block: [{ o: '###', c: '###' }], sens: 'levels',
            str: [TRI('"'), TRI("'"), DQM, SQM] },
  sql:    { name: 'SQL (Postgres / MySQL / SQL Server / SQLite / Oracle)', group: 'Data & config',
            line: [{ m: '--' }], block: [CBLOCK],
            str: [{ re: /\$([A-Za-z_]\w*)?\$/y, ml: true, esc: null, close: m => m[0] }, DBL("'"), DBL('"'), { o: '`', c: '`', esc: null }] },
  yaml:   { name: 'YAML', group: 'Data & config', line: [HASH_WS], sens: 'levels',
            str: [yamlBlock, DQ, { o: "'", c: "'", esc: null, dbl: true }] },
  ini:    { name: 'INI / .conf / .properties / .env', group: 'Data & config',
            line: [{ m: ';', ls: true }, { m: '#', ls: true }, { m: '!', ls: true }] },
  hcl:    { name: 'Terraform / HCL', group: 'Data & config', line: [HASH_WS, SLASH], block: [CBLOCK],
            str: [HEREDOC(/<<-?(\w+)(?=\n)/y), DQ] },
  nix:    { name: 'Nix', group: 'Data & config', line: [HASH_WS], block: [CBLOCK],
            str: [{ o: "''", c: "''", esc: null, ml: true }, DQM] },
  make:   { name: 'Makefile', group: 'Data & config', line: [{ m: '#', no: /\\/ }], sens: 'tabs', str: [DQ, SQ] },
  hs:     { name: 'Haskell / Elm / PureScript', group: 'Functional',
            line: [{ m: '--', no: /[!#$%&*+./<=>?@\\^|~:-]/, nx: /[!#$%&*+./<=>?@\\^|~:]/ }],
            block: [{ o: '{-', c: '-}', nest: true }], sens: 'align',
            str: [DQ, CHAR(/'(?:\\[^'\n]{1,8}|[^\\'\n])'/y)] },
  ml:     { name: 'OCaml / F#', group: 'Functional', line: [SLASH],
            block: [{ o: '(*', c: '*)', nest: true, nx: /\)/ }], sens: 'align',
            str: [TRI('"'), DQM, CHAR(/'(?:\\[^'\n]{1,8}|[^\\'\n])'/y)] },
  lisp:   { name: 'Lisp / Clojure / Scheme / Racket', group: 'Functional',
            line: [{ m: ';', no: /\\/ }], block: [{ o: '#|', c: '|#', nest: true }], str: [DQM] },
  tex:    { name: 'LaTeX / Erlang / Prolog', group: 'Functional', line: [{ m: '%', no: /[\\$]/ }], str: [DQ] },
  matlab: { name: 'MATLAB / Octave', group: 'Other',
            line: [{ m: '%' }, HASH_WS], block: [{ o: '%{', c: '\n%}', ls: true }],
            str: [{ o: '"', c: '"', esc: null, dbl: true }, { o: "'", c: "'", esc: null, dbl: true, when: p => !/[\w)\]}'.]/.test(p) }] },
  vb:     { name: 'Visual Basic / VBA / VBScript', group: 'Other',
            line: [{ m: "'" }, { m: 'REM', ci: true, ws: true, wsAfter: true }], str: [{ o: '"', c: '"', esc: null, dbl: true }] },
  pascal: { name: 'Pascal / Delphi', group: 'Other', line: [SLASH],
            block: [{ o: '{', c: '}', nx: /\$/ }, { o: '(*', c: '*)', nx: /\$/ }], str: [{ o: "'", c: "'", esc: null, dbl: true }] },
  fortran:{ name: 'Fortran', group: 'Other', line: [{ m: '!' }],
            str: [{ o: "'", c: "'", esc: null, dbl: true }, { o: '"', c: '"', esc: null, dbl: true }] },
  ada:    { name: 'Ada / VHDL', group: 'Other', line: [{ m: '--' }],
            str: [{ o: '"', c: '"', esc: null, dbl: true }, CHAR(/'.'/y)] },
  asm:    { name: 'Assembly (NASM / MASM)', group: 'Other', line: [{ m: ';' }], str: [DQ, SQ] },
  text:   { name: 'Plain text', group: 'Other' }
};

const EXT = {
  c: 'c h cpp cc cxx hpp hh hxx java js mjs cjs jsx ts tsx mts cts cs go dart jsonc json5 proto glsl hlsl cu mm sol zig v',
  rust: 'rs swift kt kts scala sc groovy gradle', php: 'php phtml', css: 'css', scss: 'scss sass less styl',
  html: 'html htm xml xhtml svg vue svelte md markdown mdx xaml csproj plist astro', py: 'py pyw pyi gyp',
  sh: 'sh bash zsh fish ksh pl pm r rmd ex exs toml tf_ graphql gql dockerfile cmake tcl awk',
  ps: 'ps1 psm1 psd1', bat: 'bat cmd', ruby: 'rb rake gemspec cr erb', lua: 'lua luau', julia: 'jl', nim: 'nim nims',
  coffee: 'coffee', sql: 'sql psql pgsql', yaml: 'yml yaml', ini: 'ini cfg conf properties env editorconfig gitconfig',
  hcl: 'tf tfvars hcl', nix: 'nix', make: 'mk mak', hs: 'hs lhs elm purs', ml: 'ml mli fs fsi fsx',
  lisp: 'lisp lsp cl el clj cljs cljc edn scm ss rkt', tex: 'tex sty cls bib erl hrl pro', matlab: 'mlx',
  vb: 'vb vba vbs bas frm cls_', pascal: 'pas pp dpr lpr', fortran: 'f90 f95 f03 f08 for f', ada: 'adb ads vhd vhdl',
  asm: 'asm nasm s', text: 'txt log csv'
};
const EXT_MAP = {};
for (const [k, v] of Object.entries(EXT)) for (const e of v.split(' ')) EXT_MAP[e] = k;
const byFileName = name => {
  const n = (name || '').toLowerCase().split(/[\\/]/).pop();
  if (/^(makefile|gnumakefile)$/.test(n)) return 'make';
  if (/^dockerfile/.test(n) || /^(\.bashrc|\.zshrc|\.profile|\.gitignore|\.dockerignore)$/.test(n)) return 'sh';
  if (/^(gemfile|rakefile|podfile|vagrantfile)$/.test(n)) return 'ruby';
  if (/^\.env/.test(n)) return 'ini';
  const e = n.includes('.') ? n.split('.').pop() : '';
  return EXT_MAP[e] || null;
};

/* ---------- content detection ---------- */
const cnt = (s, re) => (s.match(re) || []).length;
const detect = s => {
  const head = s.slice(0, 4000);
  const sb = head.match(/^#!.*?\b(python\d?|node|deno|bun|bash|sh|zsh|ruby|perl|pwsh|php|lua|julia|Rscript)\b/);
  if (sb) return { python: 'py', python3: 'py', python2: 'py', node: 'c', deno: 'c', bun: 'c', ruby: 'ruby', pwsh: 'ps', php: 'php', lua: 'lua', julia: 'julia' }[sb[1]] || 'sh';
  if (/<\?php/.test(head)) return 'php';
  if (/^\s*(<!doctype|<\?xml|<html|<template|<svg)/i.test(head) || (cnt(head, /<\/[a-z][\w-]*>/gi) > 2 && /^\s*</.test(head))) return 'html';
  if (/^\s*@echo off/im.test(head) || cnt(head, /^\s*(rem\s|::)/gim) > 1) return 'bat';
  if (cnt(head, /^\s*(SELECT|INSERT\s+INTO|UPDATE|DELETE\s+FROM|CREATE\s+(OR\s+REPLACE\s+)?(TABLE|VIEW|INDEX|FUNCTION|PROCEDURE)|ALTER\s+TABLE|WITH\s+\w+\s+AS|DROP\s+TABLE)\b/gim) > 0 && cnt(head, /\b(FROM|WHERE|JOIN|VALUES|GROUP BY|ORDER BY|PRIMARY KEY)\b/gi) > 0) return 'sql';
  if (cnt(head, /\b(Get-\w+|Set-\w+|Write-Host|Write-Output|New-Object|\$PSScriptRoot|-eq\s|-ne\s|\[CmdletBinding)/g) > 1) return 'ps';
  if (cnt(head, /^\s*(Dim\s|(Public |Private )?(Sub|Function)\s+\w+|End (Sub|Function|If)|Option Explicit)/gim) > 1) return 'vb';
  if (/^\s*\((defun|defn|define|ns|defmacro|require|import|module)\b/m.test(head) && cnt(head, /\(/g) > cnt(head, /[;{]$/gm) * 2) return 'lisp';
  if (/^\s*module\s+[\w.]+(\s*\(.*\))?\s+where\b/m.test(head) || cnt(head, /^\w+\s*::\s*.*->/gm) > 0 || /^import qualified /m.test(head)) return 'hs';
  if (/\\(documentclass|begin\{|section\{|usepackage)/.test(head)) return 'tex';
  if (/^-module\(/m.test(head)) return 'tex';
  if (cnt(head, /^\s*(program|subroutine|module|implicit none|end program|end subroutine)\b/gim) > 1 && !/:=/.test(head)) return 'fortran';
  if (/^\s*(program|unit)\s+\w+;/im.test(head) || (/\bbegin\b/i.test(head) && /\bend\./i.test(head) && /:=/.test(head))) return 'pascal';
  if (/^\s*(with|package|procedure)\s+[\w.]+(\s+is)?\b/m.test(head) && /\bend\s+\w+;/i.test(head) && /:=/.test(head)) return 'ada';
  if (/^\s*(resource|variable|provider|terraform|output|data|module)\s+"/m.test(head)) return 'hcl';
  if (/^\s*(let rec |open \w+|module \w+ =)/m.test(head) || cnt(head, /\|>/g) > 1 && /\blet\b/.test(head) && !/[;{]\s*$/m.test(head)) return 'ml';
  if (cnt(head, /^\s*(fn |let mut |impl\b|pub (fn|struct|enum)|use \w+::|fun |val |func |import (UIKit|Foundation|SwiftUI)|object \w+|case class)/gm) > 1) return 'rust';
  if (cnt(head, /^\s*(local\s+\w+|function\s+[\w.:]+\(.*\)\s*$|end\s*$)/gm) > 2 && /\bend\b/.test(head) && !/[{};]\s*$/m.test(head)) return 'lua';
  if (cnt(head, /^\s*%/gm) > 1 && (/^\s*%\{\s*$/m.test(head) || /^\s*(function\b.*=|end\s*$)/m.test(head) || !/[{}]/.test(head.replace(/%.*$/gm, '')))) return 'matlab';
  if (cnt(head, /^\s*(def |class \w+.*:\s*$|from [\w.]+ import |import [\w., ]+\s*$|elif |if .*:\s*$|for .* in .*:\s*$|@\w+)/gm) > cnt(head, /[;{}]\s*$/gm)) {
    if (/^\s*(def .*\n[\s\S]*^\s*end\s*$|require ['"]|puts |attr_accessor)/m.test(head)) return 'ruby';
    return 'py';
  }
  if (/^\s*(def \w+[^:]*$|require ['"]|puts |attr_accessor|module \w+$)/m.test(head) && /^\s*end\s*$/m.test(head)) return 'ruby';
  if (cnt(head, /^\s*(mov|push|pop|jmp|call|section|global|lea|xor|ret)\b/gim) > 2) return 'asm';
  if (cnt(head, /^\s*\[[\w .:-]+\]\s*$/gm) > 0 && cnt(head, /^\s*[\w.-]+\s*=/gm) > 1 && !/[{};]\s*$/m.test(head)) return /^\s*\w+\s*=\s*["\[{]/m.test(head) ? 'sh' : 'ini';
  if (/^\s*\$[\w-]+\s*:|@mixin|@include|&:/m.test(head) && /\{/.test(head)) return 'scss';
  if (cnt(head, /^[^{}()\n=]+\{\s*$/gm) > 0 && cnt(head, /^\s*[a-z-]+\s*:\s*[^;]+;\s*$/gm) > 1 && !/\b(function|const|let|var|return|class)\b/.test(head)) return 'css';
  const c = cnt(head, /[;{}]\s*$/gm) + cnt(head, /(^|\s)(\/\/|\/\*)/gm);
  if (c > 1) return 'c';
  if (cnt(head, /^\s*-?\s*[\w"'-]+:(\s|$)/gm) > 2 && !/[;{}]\s*$/m.test(head)) return 'yaml';
  if (/^\s*#/m.test(head) && (cnt(head, /^\s*(if|then|fi|echo|export|for|do|done)\b/gm) > 1 || /\$\{?\w+/.test(head))) return 'sh';
  if (c > 0) return 'c';
  return 'text';
};

/* ---------- the scanner ---------- */
const DIRECTIVE = /^(\/\/\s*(go:|\+build|nolint|eslint|@ts-|prettier|istanbul|c8\b|biome|#(end)?region|swiftlint|clang-format|NOLINT|ReSharper|pragma)|#\s*(type:\s*ignore|noqa|pylint|mypy|-\*-|fmt:|pragma|frozen_string_literal|shellcheck|rubocop|syntax=|escape=|region|endregion|cython:|nosec|isort:)|--\s*(\+migrate|migrate:|liquibase|name:|\$)|'\s*@|;\s*-\*-|%\s*!TEX)/i;

const prevNonWs = (src, i) => { let k = i - 1; while (k >= 0 && (src[k] === ' ' || src[k] === '\t')) k--; return k; };
const regexAllowed = (src, i) => {
  const k = prevNonWs(src, i);
  if (k < 0 || src[k] === '\n') return true;
  if (/[(,=:[!&|?{};+\-*%<>~^]/.test(src[k])) return true;
  return /(^|[^\w$])(return|typeof|case|do|else|in|of|void|yield|await|throw|delete|new)$/.test(src.slice(Math.max(0, k - 10), k + 1));
};

function scan(src, lang, o = {}) {
  const spec = SPECS[lang] || SPECS.text;
  if (spec.html) return scanHtml(src, o);
  const strip = !!o.strip, n = src.length, ranges = [];
  let i = 0;
  /* output buffer: chunks + state of the current line, so removals never re-copy the whole output */
  const parts = []; let cur = '', last = '', prevLine = '', onlyComments = true;
  const endLine = l => { if (/\S/.test(l)) { prevLine = l; if (!/^\s*#/.test(l)) onlyComments = false; } };
  const put = t => {
    if (!t) return;
    parts.push(t); last = t[t.length - 1];
    if (t.length === 1) { if (t === '\n') { endLine(cur); cur = ''; } else cur += t; return; }
    const segs = t.split('\n');
    if (segs.length === 1) { cur += t; return; }
    endLine(cur + segs[0]);
    for (let k = 1; k < segs.length - 1; k++) endLine(segs[k]);
    cur = segs[segs.length - 1];
  };
  const blankLine = () => !/\S/.test(cur);
  const dropCurLine = () => {        // remove the whitespace-only start of the current line
    let k = cur.length; cur = '';
    while (k > 0 && parts.length) { const p = parts[parts.length - 1]; if (p.length <= k) { parts.pop(); k -= p.length; } else { parts[parts.length - 1] = p.slice(0, p.length - k); k = 0; } }
    const p = parts[parts.length - 1]; last = p ? p[p.length - 1] : '';
  };
  const docPos = () => blankLine() && (onlyComments || (/:$/.test(prevLine.trimEnd()) && /^\s*((async\s+)?def\b|class\b|\))/.test(prevLine)));
  const line = spec.line || [], block = spec.block || [], strs = spec.str || [];
  const atLineStart = p => /^[ \t]*$/.test(src.slice(src.lastIndexOf('\n', p - 1) + 1, p));
  const isWs = c => c === undefined || /\s/.test(c);
  const matchOpen = (e, p) => {
    if (e.re) { e.re.lastIndex = p; const m = e.re.exec(src); return m ? m : null; }
    return src.startsWith(e.o, p) ? [e.o] : null;
  };
  const guards = (e, p, len) => {
    const prev = src[p - 1], next = src[p + len];
    if (e.no && prev !== undefined && e.no.test(prev)) return false;
    if (e.nx && next !== undefined && e.nx.test(next)) return false;
    if (e.ws && !isWs(prev)) return false;
    if (e.ls && !atLineStart(p)) return false;
    if (e.wsAfter && !isWs(next)) return false;
    if (e.pw && prev !== undefined && /[\w')\]}.]/.test(prev)) return false;
    if (e.when && !e.when(prev === undefined ? '' : prev)) return false;
    return true;
  };
  const dropTail = end => {          // remove a comment; drop its whole line if it stood alone
    i = end;
    const rest = src.slice(i, i + 400).match(/^[ \t]*(\r?\n|$)/);
    if (blankLine() && rest) { dropCurLine(); i += rest[0].length; return; }
    if (parts.length && !/\s/.test(last) && i < n && !/\s/.test(src[i])) put(' ');
  };

  outer: while (i < n) {
    /* block comments */
    for (const b of block) {
      const m = matchOpen(b, i);
      if (!m || !guards(b, i, m[0].length)) continue;
      const close = b.close ? b.close(m) : b.c;
      let j = i + m[0].length, end;
      if (b.nest) {
        let d = 1;
        while (j < n && d) {
          if (src.startsWith(b.o, j)) { d++; j += b.o.length; }
          else if (src.startsWith(close, j)) { d--; j += close.length; }
          else j++;
        }
        end = j;
      } else { const k = src.indexOf(close, j); end = k < 0 ? n : k + close.length; }
      if (!strip) { put(src.slice(i, end)); i = end; continue outer; }
      dropTail(end); continue outer;
    }
    /* strings */
    for (const s of strs) {
      const m = matchOpen(s, i);
      if (!m || !guards(s, i, m[0].length)) continue;
      let end;
      if (s.whole) end = i + m[0].length;
      else if (s.end) end = s.end(src, i + m[0].length, i);
      else {
        let close = s.close ? s.close(m) : s.c, j = i + m[0].length;
        if (close instanceof RegExp) { close.lastIndex = j - 1; const r = close.exec(src); end = r ? r.index + r[0].length : n; }
        else {
          end = n;
          while (j < n) {
            if (s.esc && src[j] === s.esc) { j += 2; continue; }
            if (src.startsWith(close, j)) {
              if (s.dbl && src.startsWith(close, j + close.length)) { j += close.length * 2; continue; }
              end = j + close.length; break;
            }
            if (!s.ml && src[j] === '\n') { end = j; break; }
            j++;
          }
        }
      }
      if (strip && s.doc && o.doc) {
        const rest = src.slice(end, end + 400).match(/^[ \t]*(\r?\n|$)/);
        if (rest && docPos()) { dropCurLine(); i = end + rest[0].length; continue outer; }
      }
      ranges.push([i, end]);
      put(src.slice(i, end)); i = end; continue outer;
    }
    /* JS-style regex literals */
    if (spec.regex && src[i] === '/' && src[i + 1] !== '/' && src[i + 1] !== '*' && regexAllowed(src, i)) {
      let j = i + 1, cls = false;
      while (j < n && src[j] !== '\n') {
        const c = src[j];
        if (c === '\\') { j += 2; continue; }
        if (c === '[') cls = true; else if (c === ']') cls = false; else if (c === '/' && !cls) break;
        j++;
      }
      if (src[j] === '/') { j++; while (/[a-z]/i.test(src[j] || '')) j++; ranges.push([i, j]); put(src.slice(i, j)); i = j; continue; }
    }
    /* line comments */
    for (const l of line) {
      const hit = l.ci ? src.substr(i, l.m.length).toLowerCase() === l.m.toLowerCase() : src.startsWith(l.m, i);
      if (!hit || !guards(l, i, l.m.length)) continue;
      let eol = src.indexOf('\n', i); if (eol < 0) eol = n;
      const text = src.slice(i, eol).replace(/\r$/, '');
      if (!strip || (o.keepDir !== false && DIRECTIVE.test(text)) || (i === 0 && text.startsWith('#!'))) { put(src.slice(i, eol)); i = eol; continue outer; }
      dropTail(eol); continue outer;
    }
    put(src[i]); i++;
  }
  return { out: parts.join(''), ranges };
}

function scanHtml(src, o) {
  const ranges = [], strip = !!o.strip;
  let out = '', last = 0;
  const re = /<!--[\s\S]*?-->|(<(script|style)\b[^>]*>)([\s\S]*?)(<\/\2\s*>)|<(pre|textarea)\b[^>]*>[\s\S]*?<\/\5\s*>/gi;
  let m;
  while ((m = re.exec(src))) {
    out += src.slice(last, m.index);
    if (m[0].startsWith('<!--')) {
      if (!strip || (o.keepDir !== false && /^<!--\s*(prettier-ignore|#|\[if|<!\[endif|htmlmin|ko\b)/i.test(m[0]))) out += m[0];
      else {
        const k = out.lastIndexOf('\n'), after = src.slice(m.index + m[0].length).match(/^[ \t]*\r?\n/);
        if (/^[ \t]*$/.test(out.slice(k + 1)) && after) { out = out.slice(0, k + 1); re.lastIndex += after[0].length; }
      }
    } else if (m[1]) {
      const inner = m[3], lang = m[2].toLowerCase() === 'style' ? 'css' : (/type=["']?(text\/x-|application\/json)/i.test(m[1]) ? 'text' : 'c');
      const r = scan(inner, lang, o), base = out.length + m[1].length;
      if (!strip) for (const [a, b] of r.ranges) ranges.push([base + a, base + b]);
      out += m[1] + r.out + m[4];
    } else { ranges.push([out.length, out.length + m[0].length]); out += m[0]; }
    last = re.lastIndex;
  }
  out += src.slice(last);
  return { out, ranges };
}

/* apply fn only outside string literals (keeps strings byte-identical) */
const outsideStrings = (s, lang, fn) => {
  if (!lang || lang === 'text') return fn(s);
  const { ranges } = scan(s, lang, { strip: false });
  if (!ranges.length) return fn(s);
  let res = '', p = 0;
  for (const [a, b] of ranges) { if (a < p) continue; res += fn(s.slice(p, a)) + s.slice(a, b); p = b; }
  return res + fn(s.slice(p));
};

/* ---------- token estimate (BPE-like heuristic) ---------- */
const est = s => {
  if (!s) return 0;
  let t = 0, m;
  const re = / ?[A-Za-z]+| ?\d+|\n+|[ \t]+| ?[^\sA-Za-z\d]+/g;
  while ((m = re.exec(s))) {
    const w = m[0], c = w.trim();
    if (/^[A-Za-z]+$/.test(c)) t += c.length <= 8 ? 1 : Math.ceil(c.length / 5);
    else if (/^\d+$/.test(c)) t += Math.ceil(c.length / 3);
    else if (!c) t += w[0] === '\n' ? w.length : Math.ceil(w.length / 12);
    else { let u = 0; for (const ch of c) u += ch.charCodeAt(0) > 127 ? 1.5 : .6; t += Math.max(1, Math.round(u)); }
  }
  return t;
};

/* ---------- prose filler ---------- */
const FILLER = [
  [/\b(basically|actually|really|literally|simply|just|kind of|sort of|very)\s+/gi, ''],
  [/\b(hi|hello|hey)( there)?,? (claude|copilot|chatgpt|there)\b[,!.]*\s*/gi, ''],
  [/\bI hope (you(’|')?re|you are) (doing )?well[.!]*\s*/gi, ''],
  [/\bI was wondering if you could\s+/gi, ''],
  [/\b(could|can|would|will) you (please )?/gi, ''],
  [/\bplease,?\s+/gi, ''],
  [/\bI (would like|want|need) you to\s+/gi, ''],
  [/\b(thanks|thank you)( so much| very much| in advance)*[!.]*\s*/gi, ''],
  [/\bhelp me (out )?with something\b[,.:\s—-]*\s*/gi, ''],
  [/\bit is important to (note|mention) that\s*/gi, ''],
  [/\bin order to\b/gi, 'to'],
  [/\bdue to the fact that\b/gi, 'because'],
  [/\bat this point in time\b/gi, 'now'],
  [/\bin the event that\b/gi, 'if'],
  [/\bwith regards? to\b/gi, 'about'],
  [/\bfor the purpose of\b/gi, 'for'],
  [/\b(is|are) able to\b/gi, 'can'],
  [/\ba (large|great) number of\b/gi, 'many'],
  [/\bthe majority of\b/gi, 'most'],
  [/\bmake sure (that )?/gi, 'ensure '],
  [/\bas well as\b/gi, 'and']
];
const SENT = '\u0001';
const filler = s => s.split(/(```[\s\S]*?```|`[^`\n]+`)/).map((part, k) => {
  if (k % 2) return part;
  for (const [re, rep] of FILLER) part = part.replace(re, (m, ...a) => {
    const off = a[a.length - 2], whole = a[a.length - 1];
    const start = off === 0 || /[.!?\n]\s*$/.test(whole.slice(0, off));
    if (!rep) return start ? SENT : '';
    return /^[A-Z]/.test(m) ? rep[0].toUpperCase() + rep.slice(1) : rep;
  });
  return part.replace(new RegExp(SENT + '+\\s*([a-z])', 'g'), (m, c) => c.toUpperCase())
    .replace(new RegExp(SENT, 'g'), '')
    .replace(/[ \t]+([,.!?])/g, '$1').replace(/([,—-])\s*([.!?])/g, '$2').replace(/^[ \t]*[,—-]\s*/gm, '');
}).join('');

/* ---------- JSON ---------- */
const isJSON = s => { const t = s.trim(); if (!/^[\[{]/.test(t)) return false; try { JSON.parse(t); return true; } catch (e) { return false; } };
const prune = v => {
  if (Array.isArray(v)) return v.map(prune);
  if (v && typeof v === 'object') {
    const o = {};
    for (const [k, x] of Object.entries(v)) {
      const p = prune(x);
      if (p === null || p === '' || (Array.isArray(p) && !p.length) || (p && typeof p === 'object' && !Array.isArray(p) && !Object.keys(p).length)) continue;
      o[k] = p;
    }
    return o;
  }
  return v;
};

/* ---------- rules, in run order ---------- */
const RULES = [
  ['ansi', 'ANSI codes', s => s.replace(/\x1b\[[0-9;?]*[A-Za-z]/g, '')],
  ['b64', 'Base64 blobs', s => s
    .replace(/data:([\w/+.-]+);base64,[A-Za-z0-9+/=]{40,}/g, (m, t) => `data:${t};base64,[${Math.round(m.length * .75 / 1024)}KB]`)
    .replace(/(^|[^A-Za-z0-9+/])([A-Za-z0-9+/]{120,}={0,2})(?![A-Za-z0-9+/])/g, (m, a, b) => `${a}[base64 ${b.length} chars]`)],
  ['com', 'Comments', (s, o, L) => scan(s, L, { strip: true, doc: o.doc, keepDir: o.keepDir }).out],
  ['json', 'JSON minify', (s, o) => { if (!isJSON(s)) return s; let v = JSON.parse(s.trim()); if (o.nulls) v = prune(v); return JSON.stringify(v); }],
  ['ts', 'Timestamps', s => s
    .replace(/\[?\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?\b\]?[ \t]*/g, '')
    .replace(/^\[?\d{2}:\d{2}:\d{2}(?:[.,]\d+)?\]?[ \t]+/gm, '')],
  ['ids', 'UUIDs and hashes', s => s
    .replace(/\b([0-9a-f]{8})-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, '$1')
    .replace(/\b(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{20,}\b/gi, m => m.slice(0, 7))],
  ['frames', 'Library stack frames', s => {
    const lib = /^\s*(at .*(node_modules|node:internal|internal\/|\(<anonymous>\))|File ".*(site-packages|dist-packages|[\\/]lib[\\/]python\d)|at (java|javax|sun|jdk|kotlin|org\.junit|org\.springframework)\.|at System\.|at Microsoft\.)/;
    const out = []; let run = 0, ind = '';
    const flush = () => { if (run) out.push(`${ind}... ${run} library frame${run > 1 ? 's' : ''}`); run = 0; };
    for (const l of s.split('\n')) { if (lib.test(l)) { if (!run) ind = l.match(/^\s*/)[0]; run++; } else { flush(); out.push(l); } }
    flush(); return out.join('\n');
  }],
  ['dedupe', 'Repeated lines', (s, o) => {
    const key = l => o.similar ? l.replace(/0x[0-9a-f]+/gi, '#').replace(/\d+/g, '#') : l;
    const out = []; let prev = null, cnt = 0, same = true, first = '';
    const flush = () => { if (prev !== null) out.push(cnt > 1 ? `${first} (×${cnt}${same ? '' : ', numbers vary'})` : first); };
    for (const l of s.split('\n')) {
      const k = key(l);
      if (k === prev && l.trim()) { cnt++; if (l !== first) same = false; }
      else { flush(); prev = k; cnt = 1; first = l; same = true; }
    }
    flush(); return out.join('\n');
  }],
  ['longn', 'Long lines', (s, o) => !o.longn || isJSON(s) ? s : s.split('\n').map(l => l.length > o.longn ? l.slice(0, o.longn) + ` …(+${l.length - o.longn})` : l).join('\n')],
  ['uni', 'Unicode punctuation', (s, o, L) => outsideStrings(s, L, x => x
    .replace(/[‘’‚′]/g, "'").replace(/[“”„″]/g, '"').replace(/[–—]/g, '-').replace(/…/g, '...')
    .replace(/[\u00a0\u2009\u202f]/g, ' ').replace(/[\u200b\ufeff]/g, ''))],
  ['filler', 'Filler words', (s, o, L) => L === 'text' || L === 'html' ? filler(s) : s],
  ['spaces', 'Double spaces', (s, o, L) => outsideStrings(s, L, x => x.replace(/(\S)[ \t]{2,}(?=\S)/g, '$1 '))],
  ['trail', 'Trailing whitespace', (s, o, L) => outsideStrings(s, L, x => x.replace(/[ \t]+(?=\r?\n|$)/g, (m, off, w) => off + m.length === w.length && w !== s ? m : ''))],
  ['ind', 'Indentation', (s, o, L) => {
    const sens = (SPECS[L] || {}).sens;
    if (o.ind === 'keep' || sens === 'align') return s;
    const mode = o.ind === 'none' && (sens === 'levels' || sens === 'tabs') ? 'one' : o.ind;
    const { ranges } = L === 'text' ? { ranges: [] } : scan(s, L, { strip: false });
    const lines = s.split('\n');
    let off = 0, r = 0;
    const prot = lines.map(l => {
      const st = off; off += l.length + 1;
      while (r < ranges.length && ranges[r][1] <= st) r++;
      return r < ranges.length && st > ranges[r][0] && st < ranges[r][1];
    });
    const ws = lines.filter((l, k) => !prot[k]).map(l => l.match(/^ */)[0].length).filter(x => x);
    const gcd = (a, b) => b ? gcd(b, a % b) : a;
    const unit = ws.length ? Math.max(1, ws.reduce(gcd)) : 1;
    return lines.map((l, k) => {
      if (prot[k]) return l;
      const m = l.match(/^[ \t]*/)[0]; if (!m) return l;
      const lvl = (m.match(/\t/g) || []).length + Math.floor((m.match(/ /g) || []).length / unit);
      const pad = mode === 'none' ? '' : sens === 'tabs' && m.includes('\t') ? '\t'.repeat(lvl) : ' '.repeat(lvl);
      return pad + l.slice(m.length);
    }).join('\n');
  }],
  ['blank', 'Blank lines', (s, o, L) => {
    if (o.blank === 'keep') return s;
    const f = x => o.blank === 'collapse' ? x.replace(/\n[ \t]*\n(?:[ \t]*\n)+/g, '\n\n') : x.replace(/\n[ \t]*(?=\n)/g, '');
    s = L === 'text' ? f(s) : outsideStrings(s, L, f);
    return s.replace(/^\s*\n/, '').replace(/\s+$/, '\n');
  }]
];
const ON = (id, o) => id === 'ind' ? o.ind && o.ind !== 'keep' : id === 'blank' ? o.blank && o.blank !== 'keep' : id === 'longn' ? o.longn > 0 : !!o[id];

function minimize(src, opts = {}, lang = 'auto') {
  src = String(src).replace(/\r\n?/g, '\n');
  const L = lang === 'auto' || !SPECS[lang] ? detect(src) : lang;
  let s = src, prev = est(s);
  const steps = [];
  for (const [id, name, f] of RULES) {
    if (!ON(id, opts)) continue;
    try { s = f(s, opts, L); } catch (e) { continue; }
    const now = est(s); steps.push({ id, name, saved: prev - now }); prev = now;
  }
  return { out: s, lang: L, steps, before: est(src), after: est(s) };
}

const PRESETS = {
  code:   { com: 1, keepDir: 1, trail: 1, uni: 1, b64: 1, json: 1, ind: 'one', blank: 'remove', longn: 0 },
  logs:   { ansi: 1, ts: 1, ids: 1, frames: 1, dedupe: 1, similar: 1, b64: 1, trail: 1, uni: 1, spaces: 1, ind: 'keep', blank: 'remove', longn: 300 },
  prompt: { uni: 1, filler: 1, spaces: 1, trail: 1, ind: 'keep', blank: 'collapse', longn: 0 },
  json:   { json: 1, nulls: 1, b64: 1, ind: 'keep', blank: 'keep', longn: 0 },
  max:    { com: 1, doc: 1, keepDir: 1, trail: 1, uni: 1, spaces: 1, json: 1, nulls: 1, b64: 1, ind: 'one', blank: 'remove', longn: 0 }
};


/* ---------- editor integration helpers (VS Code and TextMason language ids) ---------- */
const EDITOR_LANG = {
  javascript: 'c', javascriptreact: 'c', typescript: 'c', typescriptreact: 'c', c: 'c', cpp: 'c', 'cuda-cpp': 'c', csharp: 'c',
  java: 'c', go: 'c', dart: 'c', json: 'c', jsonc: 'c', json5: 'c', proto: 'c', proto3: 'c', glsl: 'c', hlsl: 'c', 'objective-c': 'c', 'objective-cpp': 'c', solidity: 'c', zig: 'c',
  rust: 'rust', swift: 'rust', kotlin: 'rust', scala: 'rust', groovy: 'rust', php: 'php', css: 'css', scss: 'scss', less: 'scss', sass: 'scss', stylus: 'scss',
  html: 'html', xml: 'html', xsl: 'html', vue: 'html', svelte: 'html', markdown: 'html', mdx: 'html', razor: 'html', astro: 'html',
  python: 'py', shellscript: 'sh', sh: 'sh', bash: 'sh', zsh: 'sh', perl: 'sh', perl6: 'sh', r: 'sh', elixir: 'sh', toml: 'sh', dockerfile: 'sh', graphql: 'sh', cmake: 'sh', tcl: 'sh', awk: 'sh',
  powershell: 'ps', bat: 'bat', ruby: 'ruby', crystal: 'ruby', lua: 'lua', luau: 'lua', julia: 'julia', nim: 'nim', coffeescript: 'coffee',
  sql: 'sql', mysql: 'sql', pgsql: 'sql', plsql: 'sql', tsql: 'sql', yaml: 'yaml', ini: 'ini', properties: 'ini', dotenv: 'ini', terraform: 'hcl', hcl: 'hcl', nix: 'nix', makefile: 'make',
  haskell: 'hs', elm: 'hs', purescript: 'hs', ocaml: 'ml', fsharp: 'ml', clojure: 'lisp', lisp: 'lisp', scheme: 'lisp', racket: 'lisp', commonlisp: 'lisp',
  latex: 'tex', tex: 'tex', bibtex: 'tex', erlang: 'tex', prolog: 'tex', matlab: 'matlab', octave: 'matlab', vb: 'vb', vba: 'vb', vbscript: 'vb',
  pascal: 'pascal', objectpascal: 'pascal', delphi: 'pascal', fortran: 'fortran', 'fortran-modern': 'fortran', ada: 'ada', vhdl: 'ada', asm: 'asm', nasm: 'asm', 'asm-intel-x86-generic': 'asm',
  plaintext: 'text', log: 'text'
};
/** Engine language for an editor document: the editor's language id first, then the file name, then content. */
const langForEditor = (languageId, fileName) => EDITOR_LANG[String(languageId || '').toLowerCase()] || byFileName(fileName) || 'auto';
const fmtN = n => n >= 10000 ? (n / 1000).toFixed(n >= 100000 ? 0 : 1) + 'k' : n.toLocaleString('en-US');
/** One-line result summary shared by both editors. */
const summary = r => {
  const sv = Math.max(0, r.before - r.after), pct = r.before ? Math.round(sv / r.before * 100) : 0;
  return `${fmtN(r.before)} → ${fmtN(r.after)} tokens (−${pct}%)`;
};
/** Options for a named preset, with the directive setting applied. */
const presetOptions = (name, keepDir = true) => ({ ...(PRESETS[name] || PRESETS.code), keepDir: !!keepDir });

const api = { SPECS, PRESETS, RULES, EDITOR_LANG, detect, byFileName, langForEditor, summary, fmtN, presetOptions, scan, minimize, est, isJSON };
if (typeof module !== 'undefined' && module.exports) module.exports = api; else root.TM = api;
})(typeof window !== 'undefined' ? window : globalThis);
