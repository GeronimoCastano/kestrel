'use strict';

const test = require('node:test');
const assert = require('node:assert');
const { spawnSync } = require('node:child_process');
const path = require('node:path');

// The tables of the standard library that the extension, the Jupyter kernel and `kestrel lsp`
// read come from the sources, and a change of a source must reach them.
for (const tool of ['generate_editor_metadata.js', 'export_builtins_metadata.js']) {
  test(`${tool} has nothing to update`, () => {
    const ran = spawnSync(process.execPath, [path.resolve(__dirname, '../../../tools', tool), '--check'], { encoding: 'utf8' });
    assert.strictEqual(ran.status, 0, ran.stderr);
  });
}
