// Preload: the single, allow-listed bridge between the sandboxed renderer and the main process.
// MOB-01: this `window.textmason` API is the only platform surface the renderer may use; a mobile shell
// (Capacitor) implements the same API with native plugins.
const { contextBridge, ipcRenderer, webUtils } = require('electron');

const INVOKE = new Set([
  'app:info', 'app:closeConfirmed', 'app:closeHold', 'app:notices',
  'store:get', 'store:set', 'store:defaults', 'store:export', 'store:import',
  'fs:read', 'fs:readChunk', 'fs:write', 'fs:writeBegin', 'fs:writeChunk', 'fs:writeEnd', 'fs:stat', 'fs:list', 'fs:readBytes', 'fs:readText',
  'fs:mkdir', 'fs:createFile', 'fs:rename', 'fs:trash', 'fs:watch', 'fs:templates', 'fs:normalize',
  'dialog:open', 'dialog:save', 'dialog:message',
  'hotexit:write', 'hotexit:remove', 'hotexit:list', 'hotexit:clearExcept',
  'search:start', 'search:cancel', 'java.index', 'java.update', 'java.resolve',
  'large:open', 'large:lines', 'large:search', 'large:close',
  'fs:compareFolders', 'fs:compareBinary',
  'git:root', 'git:status', 'git:show', 'git:log', 'git:branches', 'git:diffNames', 'git:stage', 'git:unstage',
  'tool:run', 'tool:kill', 'tool:filter', 'term:create', 'term:write', 'term:kill', 'term:external',
  'shell:openExternal', 'shell:showItem', 'clipboard:read', 'clipboard:write', 'preview:register',
  'win:setTitle', 'win:fullscreen', 'win:alwaysOnTop', 'win:print', 'menu:setKeymap',
]);
const EVENTS = new Set(['command', 'open-files', 'app:beforeClose', 'app:focus', 'fs:changed', 'search:event', 'java:event', 'large:event', 'tool:output', 'tool:exit', 'term:data', 'term:exit']);

contextBridge.exposeInMainWorld('textmason', {
  platform: process.platform,
  pathForFile: (file) => { try { return webUtils.getPathForFile(file); } catch { return null; } },
  invoke(channel, ...args) {
    if (!INVOKE.has(channel)) return Promise.reject(new Error('Channel not allowed: ' + channel));
    return ipcRenderer.invoke(channel, ...args);
  },
  on(channel, cb) {
    if (!EVENTS.has(channel)) throw new Error('Event not allowed: ' + channel);
    const fn = (_e, payload) => cb(payload);
    ipcRenderer.on(channel, fn);
    return () => ipcRenderer.removeListener(channel, fn);
  },
});
