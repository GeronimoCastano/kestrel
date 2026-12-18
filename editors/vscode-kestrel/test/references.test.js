'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const imports = require('../out/imports');
const { collectReferences, validRename } = require('../out/references');
const { loadExtension, documentFor } = require('../test-support/harness');
const { providers } = loadExtension({});

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-references-'));
fs.writeFileSync(path.join(root, 'kestrel.project'), 'package refs\n');
const mathFile = path.join(root, 'calc.kes');
const appFile = path.join(root, 'app.kes');
const math = `public function double(value : Int) : Int = value * 2\n`;
const app = `import calc.{double}\n\npublic function run(value : Int) : Int {\n    // double in a comment is not a use\n    let shadow := value + 1\n    return double(value) + double(shadow)\n}\n`;
fs.writeFileSync(mathFile, math);
fs.writeFileSync(appFile, app);
const mathModel = imports.modelFor(math, { path: mathFile, root });
const appModel = imports.modelFor(app, { path: appFile, root });

test('references find the imported declaration and every real use only', () => {
  const at = app.indexOf('double(value)');
  const found = collectReferences({ file: appFile, text: app, offset: at, model: appModel,
    documents: [{ file: appFile, text: app, model: appModel }, { file: mathFile, text: math, model: mathModel }] });
  assert.equal(found.name, 'double');
  assert.deepEqual(found.references.map(ref => path.basename(ref.file)), ['app.kes', 'app.kes', 'app.kes', 'calc.kes']);
  assert.deepEqual(found.references.filter(ref => ref.file === appFile).map(ref => ref.offset), [app.indexOf('double'), app.indexOf('double(value)'), app.lastIndexOf('double(shadow)')]);
});

test('rename names must be Kestrel identifiers', () => {
  assert.equal(validRename('twice'), true);
  assert.equal(validRename('_double2'), true);
  assert.equal(validRename('2double'), false);
  assert.equal(validRename('two words'), false);
  assert.equal(validRename(''), false);
});

test('reference provider returns declaration, import and uses across modules', async () => {
  const document = documentFor(app, appFile);
  const at = document.positionAt(app.indexOf('double(value)'));
  const locations = await providers.references.provideReferences(document, at, { includeDeclaration: true });
  assert.deepEqual(locations.map(location => path.basename(location.uri.fsPath)).sort(),
    ['app.kes', 'app.kes', 'app.kes', 'calc.kes']);
  assert.ok(locations.some(location => location.uri.fsPath === mathFile));
});

test('rename provider edits every reference with the new name', async () => {
  const document = documentFor(app, appFile);
  const at = document.positionAt(app.indexOf('double(value)'));
  const prepared = await providers.rename.prepareRename(document, at);
  assert.equal(prepared.placeholder, 'double');
  const edit = await providers.rename.provideRenameEdits(document, at, 'twice');
  assert.equal(edit.edits.length, 4);
  assert.ok(edit.edits.every(item => item.newText === 'twice'));
  assert.equal(edit.edits.filter(item => item.uri.fsPath === appFile).length, 3);
  assert.equal(edit.edits.filter(item => item.uri.fsPath === mathFile).length, 1);
});
