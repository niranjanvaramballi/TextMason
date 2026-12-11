// Word extraction for spell checking (spell check feature). Pure; shared by the renderer and tests.

const PROSE = new Set(['plaintext', 'markdown', 'text', 'log', 'restructuredtext', 'asciidoc', 'latex', 'tex', 'html', 'xml']);
/** Prose languages are checked everywhere; code languages only inside comments and strings. */
export const isProse = (languageId) => PROSE.has(String(languageId).toLowerCase());

const URLISH = /\b(?:[a-z][a-z+.-]*:\/\/|www\.)\S+|\S+@\S+\.\S+/gi;

/**
 * Words worth checking in `text`, with their offsets. camelCase and snake_case identifiers are split into parts;
 * words with digits, ALL-CAPS words, single letters and URLs/e-mail addresses are skipped.
 */
export function extractWords(text, { minLength = 3 } = {}) {
  const masked = text.replace(URLISH, (m) => ' '.repeat(m.length));
  const out = [];
  for (const m of masked.matchAll(/[\p{L}\p{M}\p{N}'’_]+/gu)) {
    const token = m[0];
    if (/\d/.test(token)) continue;
    for (const part of token.matchAll(/\p{Lu}?\p{Ll}+(?:['’]\p{Ll}+)?|\p{Lu}+(?!\p{Ll})/gu)) {
      const w = part[0].replace(/^['’]+|['’]+$/g, '');
      if (w.length < minLength || w === w.toUpperCase()) continue;
      out.push({ word: w, offset: m.index + part.index });
    }
  }
  return out;
}

/** True when a Monaco token type marks text a person wrote in a code file (comment or string). */
export const isProseToken = (type) => /comment|string/.test(type) && !/escape|regexp/.test(type);
