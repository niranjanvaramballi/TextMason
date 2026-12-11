// Boot: load Monaco through its AMD loader (same-origin textmason://app), then the ES-module workbench.
/* global require */
(function () {
  require.config({ paths: { vs: '/vendor/monaco/vs' } });
  require(['vs/editor/editor.main'], function () {
    import('./app.mjs').then((m) => m.start()).catch((e) => {
      console.error(e);
      document.body.insertAdjacentHTML('beforeend', '<pre style="position:fixed;inset:20px;background:#300;color:#fdd;padding:16px;white-space:pre-wrap;z-index:9999">TextMason failed to start:\n' + String(e && e.stack || e).replace(/</g, '&lt;') + '</pre>');
    });
  });
})();
