// Spell checking service: Hunspell-format English dictionary (dictionary-en) through nspell, loaded on first use.
// The personal dictionary is kept in the "spelling" store.
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const MAX_WORDS = 20000;

export function createSpellService({ loadDictionary = async () => (await import('dictionary-en')).default, nspell = require('nspell'), store }) {
  let checker = null; let loading = null;
  const ready = () => (checker ? Promise.resolve(checker) : (loading ||= (async () => {
    const spell = nspell(await loadDictionary());
    for (const w of (await store.get()).words || []) spell.add(w);
    checker = spell; return spell;
  })()));
  const words = (list) => {
    if (!Array.isArray(list)) throw new Error('Expected a list of words');
    return [...new Set(list.filter((w) => typeof w === 'string' && w.length > 0 && w.length < 64))].slice(0, MAX_WORDS);
  };
  return {
    /** Misspelled words among `list`. */
    async check(list) { const s = await ready(); return words(list).filter((w) => !s.correct(w)); },
    async suggest(word) { const [w] = words([word]); if (!w) return []; return (await ready()).suggest(w).slice(0, 8); },
    async add(word) {
      const [w] = words([word]); if (!w) return false;
      const s = await ready(); const st = await store.get(); const list = new Set(st.words || []);
      list.add(w); await store.set({ ...st, words: [...list].sort() }); s.add(w); return true;
    },
  };
}
