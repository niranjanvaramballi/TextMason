// Second launch on the same profile: verifies session restore + hot-exit recovery (FR-F05, FR-F06).
(async () => {
  await new Promise((r) => setTimeout(r, 1500));
  const a = await import('/app.mjs'); const { state } = await import('/state.mjs');
  const docs = [...a.wb.docs.values()];
  return {
    restoredDocs: docs.length, folder: state.folder,
    unsavedRecovered: docs.some((d) => d.model && d.model.getValue() === 'unsaved text 123' && d.dirty) ? 'PASS' : 'FAIL',
    javaTabsRestored: docs.filter((d) => /\.java$/.test(d.path || '')).length,
    largeRestored: docs.some((d) => d.kind === 'large') ? 'PASS' : 'FAIL',
  };
})();
