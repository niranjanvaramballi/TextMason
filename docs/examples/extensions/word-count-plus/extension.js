// Word Count Plus: a TextMason sample extension (status bar item, command, completion provider).
const textmason = require('textmason');

const WORD = /[\p{L}\p{N}_'-]+/gu;
const words = (text) => text.match(WORD) || [];

function count(text) {
  const min = textmason.workspace.getConfiguration('wordCountPlus').get('minWordLength', 1);
  return words(text).filter((w) => w.length >= min).length;
}

exports.activate = function activate() {
  const item = textmason.window.createStatusBarItem('right', 10);
  item.command = 'wordCountPlus.count';
  item.tooltip = 'Word Count Plus: click for details';
  const update = () => {
    const doc = textmason.editor.activeDocument;
    if (!doc) { item.hide(); return; }
    item.text = `Words: ${count(doc.getText())}`;
    item.show();
  };
  textmason.editor.onDidChangeActiveDocument(update);
  textmason.workspace.onDidChangeTextDocument((doc) => { if (doc.uri === textmason.editor.activeDocument?.uri) update(); });
  update();

  textmason.commands.registerCommand('wordCountPlus.count', async () => {
    const doc = textmason.editor.activeDocument;
    if (!doc) { textmason.window.showWarningMessage('Open a document to count its words.'); return 0; }
    const n = count(doc.getText());
    textmason.window.showInformationMessage(`${n} word${n === 1 ? '' : 's'} in ${doc.path || doc.uri}`);
    return n;
  });

  textmason.languages.registerCompletionItemProvider(['plaintext', 'markdown'], {
    provideCompletionItems(doc) {
      const min = textmason.workspace.getConfiguration('wordCountPlus').get('completionMinLength', 4);
      const freq = new Map();
      for (const w of words(doc.getText())) if (w.length >= min) freq.set(w, (freq.get(w) || 0) + 1);
      return [...freq].sort((a, b) => b[1] - a[1]).slice(0, 50)
        .map(([label, n]) => ({ label, kind: 'text', detail: `Word Count Plus: used ${n} time${n === 1 ? '' : 's'}` }));
    },
  });
};

exports.deactivate = function deactivate() {};
