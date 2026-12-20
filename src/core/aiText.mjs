// AI assistant helpers shared by the renderer and its tests: a small Markdown subset parsed into plain data (the
// renderer turns it into DOM nodes with textContent, so model text is never interpreted as HTML) and the
// transcript-to-API message conversion.

/** Split a reply into blocks: code (fenced), heading, list, paragraph. An unclosed fence (still streaming) runs to the end. */
export function parseBlocks(text) {
  const lines = String(text ?? '').replace(/\r\n?/g, '\n').split('\n');
  const blocks = []; let para = [];
  const flush = () => { if (para.length) { blocks.push({ type: 'para', inlines: parseInline(para.join('\n')) }); para = []; } };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    const fence = /^ {0,3}(`{3,}|~{3,})\s*([^`\s]*)/.exec(line);
    if (fence) {
      flush();
      const mark = fence[1]; const code = []; i++;
      const close = new RegExp(`^ {0,3}${mark[0] === '`' ? '`' : '~'}{${mark.length},}\\s*$`);
      while (i < lines.length && !close.test(lines[i])) code.push(lines[i++]);
      blocks.push({ type: 'code', lang: fence[2] || '', code: code.join('\n'), closed: i < lines.length });
      continue;
    }
    const h = /^(#{1,6})\s+(.*)$/.exec(line);
    if (h) { flush(); blocks.push({ type: 'heading', level: h[1].length, inlines: parseInline(h[2].replace(/\s+#+\s*$/, '')) }); continue; }
    const item = /^\s*(?:([-*+])|(\d{1,9})[.)])\s+(.*)$/.exec(line);
    if (item) {
      flush();
      const ordered = !item[1]; const last = blocks[blocks.length - 1];
      const list = last && last.type === 'list' && last.ordered === ordered && last.open ? last : (blocks.push({ type: 'list', ordered, items: [], open: true }), blocks[blocks.length - 1]);
      list.items.push(parseInline(item[3]));
      continue;
    }
    if (!line.trim()) { flush(); closeLists(blocks); continue; }
    closeLists(blocks); para.push(line);
  }
  flush();
  for (const b of blocks) delete b.open;
  return blocks;
}
const closeLists = (blocks) => { const last = blocks[blocks.length - 1]; if (last && last.type === 'list') last.open = false; };

/** Inline `code`, **bold** and *italic*; everything else stays literal text (links are shown, not followed). */
export function parseInline(s) {
  const out = []; const re = /(`+)([\s\S]*?[^`])\1(?!`)|\*\*([^*\n]+)\*\*|(?<![\w*])\*([^*\n]+)\*(?![\w*])/g;
  let at = 0; let m;
  while ((m = re.exec(s))) {
    if (m.index > at) out.push({ type: 'text', text: s.slice(at, m.index) });
    if (m[1]) out.push({ type: 'code', text: m[2].replace(/^ (.*) $/s, '$1') });
    else if (m[3]) out.push({ type: 'bold', text: m[3] });
    else out.push({ type: 'italic', text: m[4] });
    at = re.lastIndex;
  }
  if (at < s.length) out.push({ type: 'text', text: s.slice(at) });
  return out;
}

/**
 * Transcript entries {role, text, error?, pending?} to the API's [{role, content}]: failed or empty turns are left
 * out, turns of the same role are joined (the API expects them to alternate) and a leading assistant turn is dropped.
 */
export function toApiMessages(transcript) {
  const out = [];
  for (const t of transcript) {
    if (t.error || t.pending || !String(t.text ?? '').trim() || (t.role !== 'user' && t.role !== 'assistant')) continue;
    const last = out[out.length - 1];
    if (last && last.role === t.role) last.content += '\n\n' + t.text;
    else out.push({ role: t.role, content: t.text });
  }
  while (out.length && out[0].role !== 'user') out.shift();
  return out;
}

/** Short label for the context a message was sent with, e.g. "main.rs · rust · 12 lines selected". */
export function contextLabel(ctx) {
  if (!ctx) return '';
  const parts = [];
  if (ctx.fileName) parts.push(ctx.fileName);
  if (ctx.language) parts.push(ctx.language);
  if (ctx.selection) { const n = ctx.selection.split(/\r\n|\r|\n/).length; parts.push(n === 1 ? `${ctx.selection.length} characters selected` : `${n} lines selected`); }
  return parts.join(' · ');
}
