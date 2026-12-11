// Macro engine (FR-M01/M02). Macros are sequences of steps:
//   { t: 'type', text }        – typed text
//   { t: 'cmd', id, args? }    – a TextMason command id (which may map to an editor action)
// Recording coalesces consecutive typing. Playback is driven by an executor supplied by the UI.

export class MacroRecorder {
  constructor() { this.recording = false; this.steps = []; }
  start() { this.recording = true; this.steps = []; }
  stop() { this.recording = false; return this.steps.slice(); }
  type(text) {
    if (!this.recording || !text) return;
    const last = this.steps[this.steps.length - 1];
    if (last && last.t === 'type' && !/\n/.test(last.text)) last.text += text; else this.steps.push({ t: 'type', text });
  }
  command(id, args) {
    if (!this.recording || NON_RECORDABLE.has(id)) return;
    this.steps.push(args === undefined ? { t: 'cmd', id } : { t: 'cmd', id, args });
  }
}

export const NON_RECORDABLE = new Set(['macro.startRecording', 'macro.stopRecording', 'macro.toggleRecording', 'macro.play', 'macro.playMultiple', 'macro.playToEnd', 'workbench.commandPalette', 'workbench.quickOpen']);

/**
 * Play a macro.
 * @param {Array} steps
 * @param {{exec:(step)=>Promise<void>|void, position:()=>string, atEnd:()=>boolean}} host
 * @param {{times?:number, untilEnd?:boolean, maxIterations?:number}} opts
 * Stops "until end" when the document end is reached or the caret stops moving (prevents infinite loops).
 */
export async function playMacro(steps, host, { times = 1, untilEnd = false, maxIterations = 1_000_000 } = {}) {
  let i = 0; let lastPos = null; let lastLine = -1;
  const limit = untilEnd ? maxIterations : times;
  for (; i < limit; i++) {
    if (untilEnd) {
      if (host.atEnd()) break;
      const pos = host.position(); if (pos === lastPos) break; lastPos = pos;
      // BUG-010: stop once an iteration starts on the last line a second time (e.g. "Down" cannot move past EOF)
      const line = parseInt(pos, 10);
      if (host.isLastLine?.() && line === lastLine) break;
      lastLine = line;
    }
    for (const s of steps) await host.exec(s);
  }
  return i;
}

export const describeStep = (s) => (s.t === 'type' ? `Type "${s.text.replace(/\n/g, '⏎')}"` : `Command ${s.id}${s.args ? ' ' + JSON.stringify(s.args) : ''}`);
