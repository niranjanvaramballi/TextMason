// User tools (FR-X01..X03, FR-M07): output capture, new document, text filter.
import { expandArgs } from '/core/tooling.mjs';
import { registry } from '../commands.mjs';
import { invoke, on, dirname } from '../util.mjs';
import { quickPick, inputBox, toast } from '../ui.mjs';
import { state } from '../state.mjs';
import { output, showPanel } from './panel.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

function context() {
  const d = wb.activeDoc(); const ed = wb.activeEditor(); const m = ed?.getModel();
  const pos = m ? ed.getPosition() : null; const sel = m ? ed.getSelection() : null;
  return { filePath: d?.path || '', line: pos?.lineNumber, column: pos?.column, word: m && pos ? m.getWordAtPosition(pos)?.word || '' : '', selection: m && sel ? m.getValueInRange(sel) : '', lineText: m && pos ? m.getLineContent(pos.lineNumber) : '', workspaceDir: state.folder || '' };
}
const running = new Map();
export async function runTool(tool) {
  const d = wb.activeDoc();
  if (tool.saveFirst && d?.dirty) { if (!(await wb.saveDoc(d))) return; }
  if (/\$\(File(Path|Dir|Name)/.test(tool.command) && !d?.path) return toast('This tool needs a saved file.', 'err');
  const ctx = context(); const command = expandArgs(tool.command, ctx); const cwd = expandArgs(tool.cwd || '$(FileDir)', ctx) || state.folder || undefined;
  if (tool.action === 'filter') return filterSelection(command, cwd);
  if (tool.action === 'none') { invoke('tool:run', { command, cwd }); return toast(`Started: ${tool.name}`, 'info', { timeout: 1500 }); }
  if (tool.action === 'newdoc') {
    const id = await invoke('tool:run', { command, cwd }); let buf = '';
    running.set(id, { onData: (t) => { buf += t; }, onExit: (code) => { wb.showDoc(wb.newUntitled({ text: buf, title: `${tool.name} output` }).id); if (code) toast(`${tool.name} exited with code ${code}`, 'err'); } });
    return;
  }
  output.clear(`> ${command}   (in ${cwd || '~'})`, cwd); showPanel('output');
  const t0 = Date.now(); const id = await invoke('tool:run', { command, cwd });
  running.set(id, { onData: (t, s) => output.append(t, s === 'stderr' ? 'err' : ''), onExit: (code) => output.append(`[${tool.name} finished with exit code ${code} in ${((Date.now() - t0) / 1000).toFixed(1)} s]`, 'meta') });
}
async function filterSelection(command, cwd) {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  const sel = ed.getSelection(); const range = sel.isEmpty() ? m.getFullModelRange() : sel;
  const res = await invoke('tool:filter', { command, cwd, input: m.getValueInRange(range) });
  if (res.code !== 0 && !res.stdout) return toast(`Filter failed (exit ${res.code}): ${res.stderr.slice(0, 300)}`, 'err', { timeout: 8000 });
  m.pushStackElement(); ed.executeEdits('textmason-filter', [{ range, text: res.stdout.replace(/\r?\n$/, m.getValueInRange(range).match(/\r?\n$/) ? '$&' : '') }]); m.pushStackElement();
  if (res.stderr) toast(res.stderr.slice(0, 300), 'err');
}

export function installTools() {
  on('tool:output', ({ id, data, stream }) => running.get(id)?.onData(data, stream));
  on('tool:exit', ({ id, code }) => { running.get(id)?.onExit(code); running.delete(id); });
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Tools' });
  const tools = async () => (await invoke('store:get', 'tools')).tools || [];
  R('tools.run', 'Run User Tool…', async () => { const p = await quickPick((await tools()).map((t, i) => ({ label: t.name, description: t.command, keys: i < 4 ? `Ctrl+${i + 1}` : '', t })), { placeholder: 'Run user tool', matchOnDescription: true }); if (p) runTool(p.t); });
  R('tools.runById', 'Run User Tool by Id', async (id) => { const t = (await tools()).find((x) => x.id === id); if (t) runTool(t); });
  for (let i = 1; i <= 9; i++) R('tools.run' + i, `Run User Tool ${i}`, async () => { const t = (await tools())[i - 1]; if (t) runTool(t); else toast(`No user tool #${i}. Configure tools first.`, 'err'); });
  R('tools.configure', 'Configure User Tools (JSON)', async () => wb.showDoc((await wb.openStoreDoc('tools')).id));
  R('tools.filterAdhoc', 'Run Selection Through Command (Text Filter)…', async () => { const c = await inputBox({ placeholder: 'Command — selection is sent to stdin, stdout replaces it (e.g. sort, python script.py, awk "{print $2}")' }); if (c) filterSelection(c, state.folder || (wb.activeDoc()?.path ? dirname(wb.activeDoc().path) : undefined)); });
}
