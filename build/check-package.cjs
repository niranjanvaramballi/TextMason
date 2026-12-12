// afterPack: refuse a package that contains anything outside the allow-list (project folders, old installers).
const fs = require('node:fs');
const path = require('node:path');
const ALLOWED = new Set(['package.json', 'src', 'node_modules', 'build', 'LICENSE', 'THIRD_PARTY_NOTICES.md']);
exports.default = async function checkPackage(ctx) {
  const res = ctx.electronPlatformName === 'darwin' ? path.join(ctx.appOutDir, `${ctx.packager.appInfo.productFilename}.app`, 'Contents', 'Resources') : path.join(ctx.appOutDir, 'resources');
  const { getRawHeader } = require('@electron/asar');
  const top = Object.keys(getRawHeader(path.join(res, 'app.asar')).header.files);
  const extra = top.filter((n) => !ALLOWED.has(n));
  if (extra.length) throw new Error(`Package contains files that must not ship: ${extra.join(', ')}`);
  if (fs.existsSync(path.join(res, 'app.asar.unpacked'))) {
    const un = fs.readdirSync(path.join(res, 'app.asar.unpacked')).filter((n) => n !== 'node_modules');
    if (un.length) throw new Error(`Unpacked files outside node_modules: ${un.join(', ')}`);
  }
};
