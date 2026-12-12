'use strict';

// Completion asks the language server first and falls back to the compiler's
// own table when the server answers nothing, so a member list such as
// `Tensor.` never comes out empty.

const assert = require('assert');
const { loadExtension, documentFor } = require('../test-support/harness');

// The harness installs the vscode stand-in, so the extension loads through it.
loadExtension({});
const extension = require('../out/extension');

(async () => {
  const text = 'let a := Tensor.';
  const document = documentFor(text);
  const position = document.positionAt(text.length);

  const missing = new extension.KestrelCompletionProvider({
    active: () => true,
    completion: async () => null
  });
  const fallback = await missing.provideCompletionItems(document, position);
  const labels = fallback.map(item => item.label);
  assert(labels.includes('fromArray'), `Tensor statics from the fallback: ${labels}`);

  const tensor = 'let t := Tensor([1.0, 2.0])\nlet b := t.';
  const valueDocument = documentFor(tensor);
  const members = await missing.provideCompletionItems(valueDocument, valueDocument.positionAt(tensor.length));
  assert(
    members.some(item => item.label === 'transpose'),
    `tensor members from the fallback: ${members.map(item => item.label)}`
  );

  const serverItems = [{ label: 'zeroDays' }];
  const answered = new extension.KestrelCompletionProvider({
    active: () => true,
    completion: async () => serverItems
  });
  const fromServer = await answered.provideCompletionItems(document, position);
  assert.deepStrictEqual(fromServer.map(item => item.label), ['zeroDays']);

  console.log('kestrel completion fallback tests pass');
})();
