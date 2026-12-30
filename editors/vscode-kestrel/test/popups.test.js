'use strict';

// One popup at a time. An opened call shows its argument hint, a typed letter
// opens the completion list in its place, and the language server's answers reach
// the editor with their documentation loaded only for the highlighted item.

const test = require('node:test');
const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { loadExtension, documentFor } = require('../test-support/harness');

loadExtension({});
const extension = require('../out/extension');
const { builtinDocumentation } = require('../out/language-server');

const at = text => {
  const document = documentFor(text);
  return [document, document.positionAt(text.length)];
};

test('an opened call opens no list when the server offers no exact values', async () => {
  const provider = new extension.KestrelCompletionProvider({ active: () => true, completion: async () => null });
  for (const trigger of ['(', ',', '=', '{']) {
    const [document, position] = at(`print${trigger}`);
    assert.strictEqual(await provider.provideCompletionItems(document, position, null, { triggerCharacter: trigger }), null);
  }
});

test('the exact values of a parameter still open the list', async () => {
  const provider = new extension.KestrelCompletionProvider({
    active: () => true,
    completion: async () => [{ label: '"GET"' }]
  });
  const [document, position] = at('request(');
  const items = await provider.provideCompletionItems(document, position, null, { triggerCharacter: '(' });
  assert.deepStrictEqual(items.map(item => item.label), ['"GET"']);
});

test('the argument hint steps aside while an argument is being named', () => {
  let asked = 0;
  const provider = new extension.KestrelSignatureProvider({
    active: () => true,
    signatureHelp: async () => { asked += 1; return { signatures: [{}] }; }
  });
  const [document, position] = at('button("Save", press, wi');
  assert.strictEqual(provider.provideSignatureHelp(document, position, null, { isRetrigger: true }), null);
  assert.strictEqual(asked, 0);
  const [opened, after] = at('button("Save", press, width = ');
  return provider.provideSignatureHelp(opened, after, null, { isRetrigger: true })
    .then(help => assert.strictEqual(help.signatures.length, 1));
});

test('the type that the server names before a dot picks the built-in methods', async () => {
  const labels = async receiver => {
    const items = [];
    items.receiver = receiver;
    const provider = new extension.KestrelCompletionProvider({ active: () => true, completion: async () => items });
    const [document, position] = at('call()[0].');
    const found = await provider.provideCompletionItems(document, position, null, { triggerCharacter: '.' });
    return found.map(item => item.label);
  };
  assert((await labels('String')).includes('split'));
  assert((await labels('List[Int]')).includes('filter'));
  assert(!(await labels('Int')).includes('split'));
  // A result that may be an Error has no members of the value until `?`.
  const failed = await labels('String or Error');
  assert.deepStrictEqual(['?', 'isError', 'mapError', 'withContext'].filter(name => !failed.includes(name)), []);
  assert(!failed.includes('split'));
});

test('a member list joins the names the server and the compiler define', async () => {
  const provider = new extension.KestrelCompletionProvider({
    active: () => true,
    completion: async () => [
      { label: 'take', server: { data: { class: 'List' } } },
      { label: 'map', server: { data: { class: 'List' } } }
    ]
  });
  const [document, position] = at('words.');
  const items = await provider.provideCompletionItems(document, position, null, { triggerCharacter: '.' });
  const labels = items.map(item => item.label);
  assert(labels.includes('filter') && labels.includes('take'), labels.join(' '));
  assert.strictEqual(labels.filter(label => label === 'map').length, 1);
  assert(items.find(item => item.label === 'map').documentation, 'a compiler function keeps its documentation');
});

test('a compiler function has documentation under its internal name', () => {
  assert.match(builtinDocumentation('std.core.List.map'), /\w/);
  assert.match(builtinDocumentation('std.core.print'), /\w/);
  assert.strictEqual(builtinDocumentation('std.core.List.noSuchMethod'), '');
  assert.strictEqual(builtinDocumentation(null), '');
});

test('argument names come from the server, except where the code already says them', async () => {
  const text = 'run("Button", 480, width = 3, view)';
  const names = ['title', 'width', 'width', 'view'];
  // The server gives the place of each value, also after a name.
  const offsets = [4, 14, 27, 30];
  const { providers } = loadExtension({});
  const document = documentFor(text);
  providers.inlay.languageServer = {
    active: () => true,
    argumentNames: async () => offsets.map((offset, index) => ({
      position: document.positionAt(offset), name: names[index], count: 4
    })),
    // As the server's JSON has it.
    bindingTypes: async () => [{ position: { line: 0, character: 3 }, type: 'Probe' }]
  };
  const hints = await providers.inlay.provideInlayHints(document, {
    start: document.positionAt(0), end: document.positionAt(text.length)
  });
  assert.deepStrictEqual(hints.filter(hint => hint.kind === 2).map(hint => hint.label), ['title =', 'width =']);
  assert(hints.some(hint => hint.kind === 1 && hint.label === ': Probe'), 'the type the server gives');
});

test('a very long type is shortened in the hint and whole on hover', async () => {
  const type = `(${Array(12).fill('List[String]').join(', ')})`;
  const { providers } = loadExtension({});
  const document = documentFor('let parts := build()');
  providers.inlay.languageServer = {
    active: () => true, argumentNames: async () => [],
    bindingTypes: async () => [{ position: { line: 0, character: 9 }, type }]
  };
  const [hint] = await providers.inlay.provideInlayHints(document, {
    start: document.positionAt(0), end: document.positionAt(20)
  });
  assert.strictEqual(hint.label.length, 62);
  assert(hint.label.endsWith('…'));
  assert(hint.tooltip.value.includes(type));
  // The editor counts the hints of a whole line and drops the rest of them.
  const defaults = require('../package.json').contributes.configurationDefaults['[kestrel]'];
  assert.strictEqual(defaults['editor.inlayHints.maximumLength'], 0);
});

test('an edit to the document does not read its imports again', () => {
  const imports = require('../out/imports');
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-imports-'));
  try {
    fs.writeFileSync(path.join(root, 'kestrel.project'), '');
    const library = path.join(root, 'shapes.kes');
    fs.writeFileSync(library, 'public function area(side : Int) : Int = side * side\n');
    const options = { path: path.join(root, 'main.kes'), root };
    const source = 'import shapes.{area}\n';
    const find = text => imports.modelFor(text, options).functions.find(fn => fn.name === 'area');
    const read = fs.readFileSync;
    assert.strictEqual(find(source).parameters.length, 1);
    let reads = 0;
    fs.readFileSync = (...args) => { if (args[0] === library) reads += 1; return read(...args); };
    try { find(`${source} `); } finally { fs.readFileSync = read; }
    assert.strictEqual(reads, 0);
    // A saved change to the import is picked up.
    fs.writeFileSync(library, 'public function area(width : Int, height : Int) : Int = width * height\n');
    assert.strictEqual(find(`${source}  `).parameters.length, 2);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
