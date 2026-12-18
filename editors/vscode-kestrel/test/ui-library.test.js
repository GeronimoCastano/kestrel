'use strict';

const assert = require('assert');
const fs = require('fs');
const os = require('os');
const path = require('path');
const uiLibrary = require('../out/ui-library');
const imports = require('../out/imports');

const base = fs.mkdtempSync(path.join(os.tmpdir(), 'kestrel-ui-library-'));
try {
  const checkout = path.join(base, 'kestrel-ui');
  const workspace = path.join(base, 'play');
  fs.mkdirSync(path.join(checkout, 'framework'), { recursive: true });
  fs.mkdirSync(workspace, { recursive: true });
  fs.writeFileSync(path.join(checkout, 'framework', 'app.kes'), 'public function greeting() : String = "hello"\n');
  fs.writeFileSync(path.join(workspace, 'hello.kes'), 'import framework.app.{greeting}\n');

  assert.strictEqual(uiLibrary.discover([workspace]), checkout);
  assert.deepStrictEqual(uiLibrary.rootsFor('', [workspace], {}), [checkout]);
  assert.strictEqual(uiLibrary.fromSetting(path.join(checkout, 'framework')), checkout);

  const env = {};
  assert.deepStrictEqual(uiLibrary.configure('', [workspace], env), [checkout]);
  assert.strictEqual(env.KESTREL_LIBRARY_PATH, checkout);

  const previous = process.env.KESTREL_LIBRARY_PATH;
  process.env.KESTREL_LIBRARY_PATH = checkout;
  try {
    assert.strictEqual(imports.resolve(workspace, 'framework.app'), path.join(checkout, 'framework', 'app.kes'));
  } finally {
    if (previous === undefined) delete process.env.KESTREL_LIBRARY_PATH;
    else process.env.KESTREL_LIBRARY_PATH = previous;
  }
} finally {
  fs.rmSync(base, { recursive: true, force: true });
}

console.log('kestrel ui library tests pass');
